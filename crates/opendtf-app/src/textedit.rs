//! On-canvas text editing (the Text tool, like Photoshop's and Canva's):
//! the caret and selection over a text item's string, and what each key
//! does. Pure: positions are `char` indices into the text, and line-aware
//! moves (Up/Down, Home/End) read a [`TextLayout`].

use crate::textart::TextLayout;

/// The caret (`caret`) and the other end of the selection (`anchor`);
/// equal when nothing is selected.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct Cursor {
    pub caret: usize,
    pub anchor: usize,
}

impl Cursor {
    pub fn at(i: usize) -> Self {
        Self {
            caret: i,
            anchor: i,
        }
    }

    /// The selected range, low to high.
    pub fn range(&self) -> (usize, usize) {
        (self.caret.min(self.anchor), self.caret.max(self.anchor))
    }

    pub fn has_selection(&self) -> bool {
        self.caret != self.anchor
    }
}

/// One editing step.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Edit {
    /// Type text (replaces the selection).
    Insert(String),
    Newline,
    Backspace,
    Delete,
    Left {
        extend: bool,
    },
    Right {
        extend: bool,
    },
    Up {
        extend: bool,
    },
    Down {
        extend: bool,
    },
    Home {
        extend: bool,
    },
    End {
        extend: bool,
    },
    SelectAll,
}

/// The byte offset of character `i` in `s` (or its end).
fn byte_at(s: &str, i: usize) -> usize {
    s.char_indices().nth(i).map_or(s.len(), |(b, _)| b)
}

/// The characters in `s`.
pub fn len(s: &str) -> usize {
    s.chars().count()
}

/// The selected text.
pub fn selected(s: &str, c: &Cursor) -> String {
    let (a, b) = c.range();
    s.chars().skip(a).take(b - a).collect()
}

/// Replace the selection with `with`; the caret lands after it.
fn replace(s: &mut String, c: &mut Cursor, with: &str) {
    let (a, b) = c.range();
    let (ba, bb) = (byte_at(s, a), byte_at(s, b));
    s.replace_range(ba..bb, with);
    *c = Cursor::at(a + len(with));
}

/// Apply `e` to `text` and `c`; `layout` (of `text` before the step) serves
/// the line-aware moves. Returns whether the text changed.
pub fn apply(text: &mut String, c: &mut Cursor, e: &Edit, layout: Option<&TextLayout>) -> bool {
    let n = len(text);
    c.caret = c.caret.min(n);
    c.anchor = c.anchor.min(n);
    let go = |c: &mut Cursor, to: usize, extend: bool| {
        c.caret = to;
        if !extend {
            c.anchor = to;
        }
    };
    match e {
        Edit::Insert(t) => {
            // Line breaks typed or pasted stay; other control characters go.
            let clean: String = t
                .chars()
                .filter(|ch| *ch == '\n' || !ch.is_control())
                .collect();
            if clean.is_empty() {
                return false;
            }
            replace(text, c, &clean);
            true
        }
        Edit::Newline => {
            replace(text, c, "\n");
            true
        }
        Edit::Backspace => {
            if c.has_selection() {
                replace(text, c, "");
            } else if c.caret > 0 {
                c.anchor = c.caret - 1;
                replace(text, c, "");
            } else {
                return false;
            }
            true
        }
        Edit::Delete => {
            if c.has_selection() {
                replace(text, c, "");
            } else if c.caret < n {
                c.anchor = c.caret + 1;
                replace(text, c, "");
            } else {
                return false;
            }
            true
        }
        Edit::Left { extend } => {
            let to = if c.has_selection() && !extend {
                c.range().0
            } else {
                c.caret.saturating_sub(1)
            };
            go(c, to, *extend);
            false
        }
        Edit::Right { extend } => {
            let to = if c.has_selection() && !extend {
                c.range().1
            } else {
                (c.caret + 1).min(n)
            };
            go(c, to, *extend);
            false
        }
        Edit::Up { extend } | Edit::Down { extend } => {
            let up = matches!(e, Edit::Up { .. });
            let to = match layout {
                Some(l) if !l.lines.is_empty() => {
                    let line = l.line_of(c.caret);
                    let (x, _, _) = l.caret(c.caret);
                    match (up, line) {
                        (true, 0) => 0,
                        (true, i) => l.index_on(&l.lines[i - 1], x),
                        (false, i) if i + 1 >= l.lines.len() => n,
                        (false, i) => l.index_on(&l.lines[i + 1], x),
                    }
                }
                _ if up => 0,
                _ => n,
            };
            go(c, to.min(n), *extend);
            false
        }
        Edit::Home { extend } | Edit::End { extend } => {
            let home = matches!(e, Edit::Home { .. });
            let to = match layout.and_then(|l| l.lines.get(l.line_of(c.caret))) {
                Some(line) if home => line.start,
                Some(line) => line.end,
                // Without a layout: the paragraph's ends.
                None => {
                    let chars: Vec<char> = text.chars().collect();
                    if home {
                        chars[..c.caret]
                            .iter()
                            .rposition(|&ch| ch == '\n')
                            .map_or(0, |p| p + 1)
                    } else {
                        chars[c.caret..]
                            .iter()
                            .position(|&ch| ch == '\n')
                            .map_or(n, |p| c.caret + p)
                    }
                }
            };
            go(c, to.min(n), *extend);
            false
        }
        Edit::SelectAll => {
            *c = Cursor {
                caret: n,
                anchor: 0,
            };
            false
        }
    }
}

/// The word around character boundary `i` (double-click): letters, digits
/// and apostrophes; on a space or symbol, just that character.
pub fn word_at(text: &str, i: usize) -> Cursor {
    let chars: Vec<char> = text.chars().collect();
    let n = chars.len();
    if n == 0 {
        return Cursor::at(0);
    }
    let wordy = |ch: char| ch.is_alphanumeric() || ch == '\'' || ch == '’';
    // The character the click is on (or just before the end).
    let k = i.min(n - 1);
    if !wordy(chars[k]) {
        if k > 0 && wordy(chars[k - 1]) && i == k {
            return word_at(text, k - 1);
        }
        return Cursor {
            anchor: k,
            caret: (k + 1).min(n),
        };
    }
    let mut a = k;
    while a > 0 && wordy(chars[a - 1]) {
        a -= 1;
    }
    let mut b = k + 1;
    while b < n && wordy(chars[b]) {
        b += 1;
    }
    Cursor {
        anchor: a,
        caret: b,
    }
}

/// The paragraph around `i` (triple-click): between line breaks.
pub fn paragraph_at(text: &str, i: usize) -> Cursor {
    let chars: Vec<char> = text.chars().collect();
    let i = i.min(chars.len());
    let a = chars[..i]
        .iter()
        .rposition(|&ch| ch == '\n')
        .map_or(0, |p| p + 1);
    let b = chars[i..]
        .iter()
        .position(|&ch| ch == '\n')
        .map_or(chars.len(), |p| i + p);
    Cursor {
        anchor: a,
        caret: b,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::textart::TextLine;

    fn run(text: &str, c: Cursor, edits: &[Edit]) -> (String, Cursor) {
        let (mut t, mut c) = (text.to_string(), c);
        for e in edits {
            apply(&mut t, &mut c, e, None);
        }
        (t, c)
    }

    #[test]
    fn typing_deleting_and_newlines() {
        let (t, c) = run(
            "",
            Cursor::at(0),
            &[
                Edit::Insert("Peace".into()),
                Edit::Newline,
                Edit::Insert("Love".into()),
            ],
        );
        assert_eq!((t.as_str(), c), ("Peace\nLove", Cursor::at(10)));
        let (t, c) = run(&t, c, &[Edit::Backspace, Edit::Backspace]);
        assert_eq!((t.as_str(), c.caret), ("Peace\nLo", 8));
        let (t, c) = run(&t, Cursor::at(0), &[Edit::Delete]);
        assert_eq!((t.as_str(), c.caret), ("eace\nLo", 0));
        // At the ends nothing happens.
        let mut s = String::from("ab");
        let mut c = Cursor::at(0);
        assert!(!apply(&mut s, &mut c, &Edit::Backspace, None));
        let mut c = Cursor::at(2);
        assert!(!apply(&mut s, &mut c, &Edit::Delete, None));
        // Control characters are dropped, line breaks kept, multi-byte safe.
        let (t, _) = run("é", Cursor::at(1), &[Edit::Insert("\tñ\nü".into())]);
        assert_eq!(t, "éñ\nü");
    }

    #[test]
    fn selection_moves_and_replace() {
        // Shift+Left twice selects "ce"; typing replaces it.
        let (t, c) = run(
            "Peace",
            Cursor::at(5),
            &[Edit::Left { extend: true }, Edit::Left { extend: true }],
        );
        assert_eq!(selected(&t, &c), "ce");
        let (t, c) = run(&t, c, &[Edit::Insert("RL".into())]);
        assert_eq!((t.as_str(), c), ("PeaRL", Cursor::at(5)));
        // Left / Right without Shift collapse a selection to its side.
        let sel = Cursor {
            caret: 4,
            anchor: 1,
        };
        assert_eq!(
            run("Peace", sel, &[Edit::Left { extend: false }]).1,
            Cursor::at(1)
        );
        assert_eq!(
            run("Peace", sel, &[Edit::Right { extend: false }]).1,
            Cursor::at(4)
        );
        // Select all, then Backspace clears.
        let (t, c) = run("Peace", Cursor::at(2), &[Edit::SelectAll, Edit::Backspace]);
        assert_eq!((t.as_str(), c), ("", Cursor::at(0)));
        // Home / End without a layout: the paragraph's ends.
        let (_, c) = run("ab\ncde", Cursor::at(4), &[Edit::Home { extend: false }]);
        assert_eq!(c.caret, 3);
        let (_, c) = run("ab\ncde", Cursor::at(0), &[Edit::End { extend: true }]);
        assert_eq!(
            c,
            Cursor {
                caret: 2,
                anchor: 0
            }
        );
    }

    fn line(start: usize, end: usize, top: f32) -> TextLine {
        TextLine {
            start,
            end,
            xs: (0..=end - start).map(|k| 10.0 * k as f32).collect(),
            top,
            bottom: top + 20.0,
            base: top + 15.0,
        }
    }

    #[test]
    fn up_down_home_end_follow_the_layout() {
        // "abcd ef" wrapped as "abcd " | "ef".
        let l = TextLayout {
            w: 100,
            h: 40,
            pad: [0.0, 0.0],
            lines: vec![line(0, 5, 0.0), line(5, 7, 20.0)],
        };
        let text = "abcd ef";
        let mut t = text.to_string();
        // The caret after "a" (x = 10) goes down to after "e".
        let mut c = Cursor::at(1);
        apply(&mut t, &mut c, &Edit::Down { extend: false }, Some(&l));
        assert_eq!(c.caret, 6);
        apply(&mut t, &mut c, &Edit::Up { extend: false }, Some(&l));
        assert_eq!(c.caret, 1);
        // Down on the last line goes to the end, Up on the first to 0.
        let mut c = Cursor::at(6);
        apply(&mut t, &mut c, &Edit::Down { extend: false }, Some(&l));
        assert_eq!(c.caret, 7);
        let mut c = Cursor::at(2);
        apply(&mut t, &mut c, &Edit::Up { extend: false }, Some(&l));
        assert_eq!(c.caret, 0);
        // Home / End of the wrapped line; a caret at the wrap is on line 2.
        let mut c = Cursor::at(6);
        apply(&mut t, &mut c, &Edit::Home { extend: false }, Some(&l));
        assert_eq!(c.caret, 5);
        assert_eq!(l.line_of(5), 1);
        assert_eq!(l.caret(5), (0.0, 20.0, 40.0));
        let mut c = Cursor::at(1);
        apply(&mut t, &mut c, &Edit::End { extend: false }, Some(&l));
        assert_eq!(c.caret, 5);
    }

    #[test]
    fn hit_test_finds_the_nearest_boundary() {
        let l = TextLayout {
            w: 100,
            h: 40,
            pad: [0.0, 0.0],
            lines: vec![line(0, 4, 0.0), line(5, 8, 20.0)],
        };
        assert_eq!(l.index_at(14.0, 5.0), 1);
        assert_eq!(l.index_at(16.0, 5.0), 2);
        assert_eq!(l.index_at(-5.0, 25.0), 5);
        assert_eq!(l.index_at(500.0, 25.0), 8);
        // Below everything: the last line.
        assert_eq!(l.index_at(0.0, 500.0), 5);
        // A caret at the end of a line before a line break stays on it.
        assert_eq!(l.line_of(4), 0);
    }

    #[test]
    fn words_and_paragraphs() {
        let t = "Peace love's  stitch\nnext";
        assert_eq!(selected(t, &word_at(t, 7)), "love's");
        assert_eq!(selected(t, &word_at(t, 0)), "Peace");
        // Right after a word: that word.
        assert_eq!(selected(t, &word_at(t, 5)), "Peace");
        assert_eq!(selected(t, &word_at(t, 13)), " ");
        assert_eq!(selected(t, &paragraph_at(t, 3)), "Peace love's  stitch");
        assert_eq!(selected(t, &paragraph_at(t, 22)), "next");
        assert_eq!(word_at("", 0), Cursor::at(0));
    }
}
