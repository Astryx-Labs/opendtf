//! The job queue's UI: the Queue | History panel (in place of the
//! inspector), the status-bar chip, the safety banner, the Print sheet ▾
//! menu, the "added to the queue" note and the queue's dialogs.

use rune::tok::type_;
use rune::{
    Color, Cursor, Drag, El, Phase, ScrollSpec, SurfaceFit, TextStyle, Tx, col, el, row, text,
};
use rune_kit::{Button, ButtonVariant, Dialog, Kit, NumberField, Placement, Popover, TextInput};

use crate::icons;
use crate::queue::{Confirm, HistoryEntry, Hold, JobId, Outcome, QueueJob, Tab, fmt_min};
use crate::view::{c, muted, txt};
use crate::view_kit;
use crate::{State, cost};

/// The panel's width.
pub const PANEL_W: f32 = 400.0;
/// A queue card's height plus the gap below it (drag to reorder).
const CARD_PITCH: f32 = 98.0;

const TITLE: TextStyle = TextStyle::new(13.0, 600.0);
const SMALL: TextStyle = TextStyle::new(11.5, 400.0).features("'tnum' 1");
const TAG: TextStyle = TextStyle::new(10.5, 600.0);

fn panel_bg() -> Color {
    c(0x161920)
}
fn card_bg() -> Color {
    c(0x1b1f27)
}
fn card_line() -> Color {
    c(0x2c313b)
}
fn line() -> Color {
    c(0x262a33)
}
fn blue() -> Color {
    c(0x5aa9ff)
}

fn small(t: impl Into<String>) -> El {
    text(t.into()).font(SMALL).color(muted()).max_lines(1)
}

/// A pill-shaped button: `primary` is the light one.
fn pill(key: &str, label: &str, primary: bool, f: impl Fn(&mut State) + 'static) -> El {
    let (fill, hover, ink, edge) = if primary {
        (Some(c(0xe8eaee)), c(0xffffff), c(0x0e1013), None)
    } else {
        (None, c(0x23272f), c(0xc9cdd4), Some(c(0x3a404c)))
    };
    let mut b = row()
        .key(key.to_string())
        .role("button")
        .label(label.to_string())
        .focusable(true)
        .px(12.0)
        .h(28.0)
        .radius(7.0)
        .center()
        .hover(hover)
        .cursor(Cursor::Pointer)
        .child(
            text(label.to_string())
                .font(TextStyle::new(12.0, 600.0))
                .color(ink)
                .max_lines(1),
        )
        .on_press(move |s: &mut State| f(s));
    if let Some(f) = fill {
        b = b.fill(f);
    }
    if let Some(e) = edge {
        b = b.border(1.0, e);
    }
    b
}

/// "13 × 40.1 in" / "330 × 1018 mm".
fn size_text(s: &State, w_mm: f32, l_mm: f32) -> String {
    if s.inch {
        format!("{:.0} × {:.1} in", w_mm / 25.4, l_mm / 25.4)
    } else {
        format!("{w_mm:.0} × {l_mm:.0} mm")
    }
}

fn designs(n: usize) -> String {
    format!("{n} {}", if n == 1 { "design" } else { "designs" })
}

/// "6.8 ml · 1.04 m · ≈ 9 min · $1.45".
fn use_text(s: &State, j: &QueueJob) -> String {
    let e = &j.info.est;
    format!(
        "{:.1} ml · {:.2} m · ≈ {} · {}",
        e.ink_ml,
        e.film_mm / 1000.0,
        fmt_min(e.secs),
        s.prices.money(e.cost)
    )
}

fn tag(t: &str, fill: u32, ink: u32) -> El {
    row()
        .px(8.0)
        .h(20.0)
        .radius(10.0)
        .center()
        .fill(c(fill))
        .child(text(t.to_string()).font(TAG).color(c(ink)).max_lines(1))
}

fn thumb(px: Option<&rune::Pixels>, w: f32, h: f32) -> El {
    let b = el()
        .size(w, h)
        .radius(4.0)
        .clip_rounded(4.0)
        .fill(c(0x2a2d34))
        .border(1.0, card_line());
    match px {
        Some(p) => b.pixels_fit(p, SurfaceFit::Fill),
        None => b,
    }
}

// ── the status-bar chip ───────────────────────────────────────────────

/// "Queue · job 1 of 3 · ≈ 31 min left": hidden while the queue is empty,
/// amber when paused or waiting, red when stopped. Opens the panel.
pub fn chip(s: &State) -> Option<El> {
    let q = &s.jobs;
    if q.is_empty() {
        return None;
    }
    let left = q.jobs.len();
    let jobs_left = format!("{left} {} left", if left == 1 { "job" } else { "jobs" });
    let (label, fill, ink) = if q.stop.is_some() {
        (format!("Queue paused · {jobs_left}"), 0x3a2626, 0xffd2cb)
    } else if q.active.is_some() {
        let n = q.run_done + 1;
        let m = q.run_done + q.jobs.len();
        (
            format!(
                "Queue · job {n} of {m} · ≈ {} left",
                fmt_min(q.secs_left(s.active_done()))
            ),
            0x1f3350,
            0xcfe4ff,
        )
    } else if !q.armed {
        (format!("Queue paused · {jobs_left}"), 0x3a3220, 0xf3d68a)
    } else if let Some(h) = q.hold() {
        (
            match h {
                Hold::FilmLow { .. } => format!("Queue waiting for film · {jobs_left}"),
                Hold::BeforeJob(_) => format!("Queue waiting for you · {jobs_left}"),
            },
            0x3a3220,
            0xf3d68a,
        )
    } else {
        (
            format!("Queue · waiting for the printer · {jobs_left}"),
            0x1f3350,
            0xcfe4ff,
        )
    };
    let open = q.ui.open;
    Some(
        row()
            .key("queue-chip")
            .role("button")
            .label(label.clone())
            .focusable(true)
            .gap(8.0)
            .px(10.0)
            .h(22.0)
            .radius(6.0)
            .center_y()
            .fill(c(fill))
            .hover(c(fill + 0x0a0a0a))
            .cursor(Cursor::Pointer)
            .help(
                if open {
                    "Hide the queue"
                } else {
                    "Show the queue"
                }
                .to_string(),
            )
            .child(rune::icon(&icons::QUEUE, 12.0).color(c(ink)))
            .child(
                text(label)
                    .font(TextStyle::new(12.0, 600.0))
                    .color(c(ink))
                    .max_lines(1),
            )
            .child(
                rune::icon(
                    if open {
                        &icons::CHEVRON
                    } else {
                        &icons::CHEVRON_UP
                    },
                    10.0,
                )
                .color(c(ink)),
            )
            .on_press(|s: &mut State| s.jobs.ui.open = !s.jobs.ui.open),
    )
}

// ── the safety banner ─────────────────────────────────────────────────

/// "Queue paused: “…” stopped at pass X of Y", why, Restart / Skip.
pub fn safety_banner(s: &State) -> Option<El> {
    let st = s.jobs.stop.as_ref()?;
    let title = if st.total > 0 {
        format!(
            "Queue paused: “{}” stopped at pass {} of {}",
            st.name, st.done, st.total
        )
    } else {
        format!("Queue paused: “{}” couldn't start", st.name)
    };
    let others = s.jobs.jobs.len() > 1;
    let skip = row()
        .key("queue-skip")
        .role("button")
        .label(if others { "Skip to next" } else { "Remove job" })
        .focusable(true)
        .px(14.0)
        .h(32.0)
        .radius(8.0)
        .center()
        .border(1.0, c(0x7a4a44))
        .hover(c(0x4a2e2e))
        .cursor(Cursor::Pointer)
        .help(
            if others {
                "Leave this job (it stays in the history) and start the next"
            } else {
                "Leave this job (it stays in the history)"
            }
            .to_string(),
        )
        .child(
            text(if others { "Skip to next" } else { "Remove job" })
                .font(TextStyle::new(13.0, 400.0))
                .color(c(0xffd2cb)),
        )
        .on_press(|s: &mut State| s.queue_skip());
    let restart = row()
        .key("queue-restart")
        .role("button")
        .label("Restart this job")
        .focusable(true)
        .px(14.0)
        .h(32.0)
        .radius(8.0)
        .center()
        .fill(c(0xe8eaee))
        .hover(c(0xffffff))
        .cursor(Cursor::Pointer)
        .help("Print this job again from the start (a stopped sheet can't be resumed)".to_string())
        .child(
            text("Restart this job")
                .font(TextStyle::new(13.0, 600.0))
                .color(c(0x0e1013)),
        )
        .on_press(|s: &mut State| s.queue_restart());
    Some(
        row()
            .key("queue-safety")
            .w_full()
            .gap(14.0)
            .px(18.0)
            .py(12.0)
            .center_y()
            .fill(c(0x3a2626))
            .border_sides([0.0, 0.0, 1.0, 0.0], c(0x5a3434))
            .child(rune::icon(&icons::WARN, 18.0).color(c(0xff8a7a)))
            .child(
                col()
                    .grow(1.0)
                    .shrink()
                    .min_w(0.0)
                    .gap(2.0)
                    .child(
                        text(title)
                            .role("alert")
                            .font(TextStyle::new(14.0, 600.0))
                            .color(c(0xffd2cb))
                            .max_lines(1),
                    )
                    .child(
                        text(st.reason.clone())
                            .font(TextStyle::new(12.5, 400.0))
                            .color(c(0xe9b8b0))
                            .w_full()
                            .wrap(),
                    ),
            )
            .child(restart)
            .child(skip),
    )
}

// ── Print sheet ▾ ─────────────────────────────────────────────────────

/// The menu under Print sheet's ▾: Add to queue, Print now, copies.
pub fn print_menu(s: &State, k: &Kit, trigger: El, layer: &mut Vec<El>) -> El {
    let e = s.sheet_estimate();
    let money = s.prices.money(e.cost(&s.prices).total);
    let size = size_text(s, s.roll_mm, s.length_mm());
    let busy = !s.idle();
    let queued_after = s.jobs.active.is_some() || s.jobs.armed || busy;
    let add_sub = format!(
        "{} {size} · ≈ {} · {money}",
        if queued_after {
            "Prints after the current job."
        } else if s.jobs.is_empty() {
            "Waits in the queue until you start it."
        } else {
            "Prints after the jobs in the queue."
        },
        fmt_min(e.secs)
    );
    let entry = |key: &'static str,
                 ic: &'static rune::Icon,
                 title: &str,
                 sub: String,
                 keys: &str,
                 on: bool,
                 f: fn(&mut State)| {
        let mut r = row()
            .key(key)
            .role("menuitem")
            .label(title.to_string())
            .w_full()
            .gap(12.0)
            .px(12.0)
            .py(10.0)
            .radius(7.0)
            .child(col().pt(2.0).child(rune::icon(ic, 16.0).color(if on {
                c(0xcfe4ff)
            } else {
                muted()
            })))
            .child(
                col()
                    .grow(1.0)
                    .shrink()
                    .min_w(0.0)
                    .gap(3.0)
                    .child(
                        text(title.to_string())
                            .font(TextStyle::new(13.5, 600.0))
                            .color(if on { txt() } else { muted() }),
                    )
                    .child(text(sub).font(type_::LABEL).color(muted()).w_full().wrap()),
            )
            .child(
                text(keys.to_string())
                    .font(TextStyle::new(11.0, 400.0))
                    .color(c(0x8a919d)),
            );
        if on {
            if key == "menu-add-queue" {
                r = r.fill(c(0x262b35));
            }
            r = r
                .focusable(true)
                .hover(c(0x262b35))
                .cursor(Cursor::Pointer)
                .on_press(move |s: &mut State| f(s));
        }
        r
    };
    let can_add = !s.items.is_empty();
    let menu = col()
        .w_full()
        .gap(2.0)
        .child(entry(
            "menu-add-queue",
            &icons::QUEUE,
            "Add to queue",
            add_sub,
            "⇧⌘P",
            can_add,
            |s| s.add_to_queue(),
        ))
        .child(entry(
            "menu-print-now",
            &icons::PRINT,
            "Print now",
            if busy {
                "Available when the printer is free".to_string()
            } else {
                "Plan the job, then print it on the M1630 Pro".to_string()
            },
            "⌘P",
            can_add && !busy,
            |s| s.request_print(),
        ))
        .child(el().w_full().h(1.0).fill(card_line()).my(4.0))
        .child({
            let mut r = row()
                .key("menu-add-copies")
                .role("menuitem")
                .label("Add copies of this sheet to the queue…")
                .w_full()
                .px(12.0)
                .py(9.0)
                .radius(7.0)
                .child(
                    text("Add copies of this sheet to the queue…")
                        .font(TextStyle::new(12.5, 400.0))
                        .color(if can_add { c(0xc9cdd4) } else { muted() }),
                );
            if can_add {
                r = r
                    .focusable(true)
                    .hover(c(0x262b35))
                    .cursor(Cursor::Pointer)
                    .on_press(|s: &mut State| {
                        s.jobs.ui.add_menu = false;
                        s.jobs.ui.copies_open = true;
                    });
            }
            r
        });
    Popover::new("print-menu")
        .trigger(trigger)
        .placement(Placement::BottomEnd)
        .width(330.0)
        .child(menu)
        .open(s.jobs.ui.add_menu)
        .on_close(|s: &mut State| s.jobs.ui.add_menu = false)
        .build(k, layer)
}

// ── the toast ─────────────────────────────────────────────────────────

/// "“…” added to the queue: job 2 of 2, starts in ≈ 6 min. · Show queue",
/// centered near the bottom of the canvas.
pub fn toast(s: &State) -> Option<El> {
    let (msg, _) = s.jobs.ui.toast.as_ref()?;
    let w = if s.view_size[0] > 1.0 {
        s.view_size[0]
    } else {
        820.0
    };
    let h = if s.view_size[1] > 1.0 {
        s.view_size[1]
    } else {
        640.0
    };
    let tw = (w - 32.0).min(640.0);
    Some(
        row()
            .key("queue-toast")
            .role("status")
            .absolute((w - tw) / 2.0, h - 70.0)
            .w(tw)
            .gap(14.0)
            .px(16.0)
            .py(12.0)
            .radius(10.0)
            .center_y()
            .fill(card_bg())
            .border(1.0, card_line())
            .child(rune::icon(&icons::CHECK, 16.0).color(c(0x3ecf8e)))
            .child(
                text(msg.clone())
                    .font(TextStyle::new(13.0, 400.0))
                    .color(txt())
                    .grow(1.0)
                    .shrink()
                    .wrap(),
            )
            .child(
                text(if s.jobs.ui.open {
                    "Hide queue"
                } else {
                    "Show queue"
                })
                .key("queue-toast-show")
                .role("button")
                .font(TextStyle::new(13.0, 600.0))
                .color(blue())
                .cursor(Cursor::Pointer)
                .on_press(|s: &mut State| {
                    s.jobs.ui.open = !s.jobs.ui.open;
                    s.jobs.ui.tab = Tab::Queue;
                    s.jobs.ui.toast = None;
                }),
            ),
    )
}

// ── the panel ─────────────────────────────────────────────────────────

/// Queue | History, in place of the inspector.
pub fn panel(s: &State, k: &Kit, layer: &mut Vec<El>) -> El {
    let tab = s.jobs.ui.tab;
    let tab_btn = |key: &'static str, name: &str, t: Tab| {
        let on = tab == t;
        col()
            .key(key)
            .role("tab")
            .label(name.to_string())
            .focusable(true)
            .cursor(Cursor::Pointer)
            .child(
                text(name.to_string())
                    .font(TextStyle::new(13.0, if on { 600.0 } else { 400.0 }))
                    .color(if on { txt() } else { muted() })
                    .px(12.0)
                    .py(9.0),
            )
            .children(on.then(|| el().w_full().h(2.0).fill(txt())))
            .children((!on).then(|| el().w_full().h(2.0)))
            .on_press(move |s: &mut State| s.jobs.ui.tab = t)
    };
    let close = rune_kit::IconButton::new(&icons::CLOSE)
        .variant(rune_kit::IconButtonVariant::Ghost)
        .help("Close the queue panel".to_string())
        .size_px(24.0, 24.0)
        .on_press(|s: &mut State| s.jobs.ui.open = false)
        .build(k)
        .key("queue-close");
    let tabs = row()
        .w_full()
        .pt(12.0)
        .px(14.0)
        .gap(4.0)
        .border_sides([0.0, 0.0, 1.0, 0.0], line())
        .child(tab_btn("queue-tab", "Queue", Tab::Queue))
        .child(tab_btn("history-tab", "History", Tab::History))
        .child(el().grow(1.0))
        .child(col().pb(6.0).child(close));
    let body = match tab {
        Tab::Queue => queue_tab(s, k),
        Tab::History => history_tab(s, k),
    };
    let _ = layer;
    col()
        .key("queue-panel")
        .w(PANEL_W)
        .h_full()
        .fill(panel_bg())
        .border_sides([0.0, 0.0, 0.0, 1.0], line())
        .child(tabs)
        .child(body)
}

fn queue_tab(s: &State, k: &Kit) -> El {
    let q = &s.jobs;
    let mut list = col().w_full().gap(10.0).padding(12.0);
    if q.is_empty() {
        list = list.child(
            col()
                .w_full()
                .gap(6.0)
                .py(24.0)
                .center()
                .child(text("No jobs in the queue").font(TITLE).color(txt()))
                .child(
                    text("Print sheet ▾ → Add to queue (⇧⌘P) adds this sheet as it is now.")
                        .font(type_::LABEL)
                        .color(muted())
                        .w_full()
                        .wrap(),
                ),
        );
    }
    let hold = q.hold();
    let first_waiting = q.next_job().map(|j| j.info.id);
    for (i, j) in q.jobs.iter().enumerate() {
        list = list.child(job_card(s, k, i, j, first_waiting == Some(j.info.id)));
        if let Some(Hold::BeforeJob(id)) = &hold
            && *id == j.info.id
        {
            list = list.child(before_job_card(j));
        }
    }
    if let Some(card) = film_card(s, hold.as_ref()) {
        list = list.child(card);
    }
    list = list.child(settings_card(s, k));
    let t = q.totals();
    let footer_text = if q.is_empty() {
        "No jobs".to_string()
    } else {
        format!(
            "{} {} · {:.1} m film · {} ink · ≈ {} · {}",
            t.jobs,
            if t.jobs == 1 { "job" } else { "jobs" },
            t.film_mm / 1000.0,
            cost::fmt_ml(t.ink_ml),
            fmt_min(q.secs_left(s.active_done())),
            s.prices.money(t.cost)
        )
    };
    let (main_label, main_help) = if q.stop.is_some() {
        (
            "Queue stopped",
            "Restart or skip the stopped job first (banner above)",
        )
    } else if q.armed {
        (
            "Pause queue",
            "The job printing now finishes; nothing starts after it",
        )
    } else if q.active.is_some() {
        ("Resume queue", "Go on with the next job after this one")
    } else {
        (
            "Start queue",
            "The printer will move: film loaded and you're at the printer?",
        )
    };
    let can_main = q.stop.is_none() && (q.active.is_some() || q.waiting_count() > 0);
    let mut main = row()
        .key("queue-main")
        .role("button")
        .label(main_label)
        .grow(1.0)
        .h(34.0)
        .radius(8.0)
        .center()
        .help(main_help.to_string())
        .fill(if !q.armed && can_main {
            c(0xe8eaee)
        } else {
            c(0x262b35)
        })
        .child(
            text(main_label)
                .font(TextStyle::new(13.0, 600.0))
                .color(if !can_main {
                    muted()
                } else if !q.armed {
                    c(0x0e1013)
                } else {
                    txt()
                }),
        );
    if can_main {
        main = main
            .focusable(true)
            .cursor(Cursor::Pointer)
            .hover(if q.armed { c(0x2f3540) } else { c(0xffffff) })
            .on_press(|s: &mut State| s.queue_toggle());
    }
    let waiting = q.waiting_count();
    let mut clear = row()
        .key("queue-clear")
        .role("button")
        .label("Clear the queue")
        .h(34.0)
        .px(14.0)
        .radius(8.0)
        .center()
        .border(1.0, c(0x3a404c))
        .help("Remove the jobs waiting in the queue".to_string())
        .child(
            text("Clear")
                .font(TextStyle::new(13.0, 400.0))
                .color(if waiting > 0 { c(0xc9cdd4) } else { muted() }),
        );
    if waiting > 0 {
        clear = clear
            .focusable(true)
            .cursor(Cursor::Pointer)
            .hover(c(0x23272f))
            .on_press(|s: &mut State| s.jobs.ui.confirm = Some(Confirm::ClearQueue));
    }
    col()
        .w_full()
        .grow(1.0)
        .shrink()
        .min_h(0.0)
        .child(
            col()
                .w_full()
                .grow(1.0)
                .shrink()
                .min_h(0.0)
                .scroll(ScrollSpec {
                    stick_bottom: false,
                })
                .child(list),
        )
        .child(
            col()
                .w_full()
                .gap(10.0)
                .px(14.0)
                .py(12.0)
                .border_sides([1.0, 0.0, 0.0, 0.0], line())
                .child(small(footer_text))
                .child(row().w_full().gap(8.0).child(main).child(clear)),
        )
}

fn job_card(s: &State, k: &Kit, index: usize, j: &QueueJob, next: bool) -> El {
    let q = &s.jobs;
    let id = j.info.id;
    let active = q.active.filter(|a| a.id == id);
    let stopped = q.stop.as_ref().filter(|st| st.job == id);
    let (card_fill, card_edge) = if stopped.is_some() {
        (0x2a1f22, 0x5a3434)
    } else if active.is_some() {
        (0x1b2433, 0x2f4a70)
    } else {
        (0x1b1f27, 0x2c313b)
    };
    let the_tag = if stopped.is_some() {
        tag("Stopped", 0x4a2a2a, 0xffb3a8)
    } else if let Some(a) = active {
        if a.printing {
            match s.print_flow.phase() {
                Some(crate::print::Phase::Paused | crate::print::Phase::PausedCapped) => {
                    tag("Paused", 0x3a3220, 0xf3d68a)
                }
                Some(crate::print::Phase::Canceling) => tag("Stopping", 0x4a2a2a, 0xffb3a8),
                _ => tag("Printing", 0x1f3350, 0xcfe4ff),
            }
        } else {
            tag("Preparing", 0x1f3350, 0xcfe4ff)
        }
    } else if next && q.armed {
        tag("Next", 0x262b35, 0xc9cdd4)
    } else if q.armed {
        tag("Queued", 0x262b35, 0x9aa1ad)
    } else {
        tag("Waiting", 0x262b35, 0x9aa1ad)
    };
    let meta = format!(
        "{} · {}",
        size_text(s, j.info.width_mm, j.info.length_mm),
        designs(j.info.designs.len())
    );
    let renaming = q.ui.renaming.as_ref().filter(|(rid, _)| *rid == id);
    let name: El = match renaming {
        Some((_, edit)) => TextInput::new(edit)
            .label("Job name")
            .on_edit(|s: &mut State| &mut s.jobs.ui.renaming.as_mut().expect("renaming").1)
            .on_action(|s: &mut State, _: &mut Tx| s.commit_rename())
            .on_key(|s: &mut State, ev: &rune::KeyEvent, _: &mut Tx| {
                if ev.key == rune::Key::Escape {
                    s.jobs.ui.renaming = None;
                    true
                } else {
                    false
                }
            })
            .width(None)
            .build(k)
            .w_full()
            .key("queue-rename"),
        None => text(j.info.name.clone())
            .key(format!("queue-name-{id}"))
            .font(TextStyle::new(13.5, 600.0))
            .color(txt())
            .max_lines(1)
            .cursor(Cursor::Text)
            .help("Click to rename".to_string())
            .on_press(move |s: &mut State| s.start_rename(id)),
    };
    let movable = active.is_none();
    let grip = {
        let g = col()
            .key(format!("queue-grip-{id}"))
            .w(14.0)
            .h(64.0)
            .center()
            .child(rune::icon(&icons::GRIP, 14.0).color(if movable {
                c(0x5d636e)
            } else {
                c(0x33373f)
            }));
        if movable {
            g.cursor(Cursor::Grab)
                .help("Drag to change the order".to_string())
                .on_drag(
                    move |s: &mut State, d: &mut Drag, _: &mut Tx| match d.phase {
                        Phase::Down => s.jobs.ui.drag = Some((id, 0.0)),
                        Phase::Up => {
                            let steps = (d.dy / CARD_PITCH).round() as isize;
                            s.jobs.ui.drag = None;
                            let to = (index as isize + steps).max(0) as usize;
                            if s.jobs.move_to(id, to) {
                                s.jobs.save();
                            }
                        }
                        _ => s.jobs.ui.drag = Some((id, d.dy)),
                    },
                )
        } else {
            g
        }
    };
    let remove = movable.then(|| {
        row()
            .key(format!("queue-remove-{id}"))
            .role("button")
            .label("Remove from queue")
            .focusable(true)
            .size(26.0, 26.0)
            .radius(6.0)
            .center()
            .fill(c(0x262b35))
            .hover(c(0x343b48))
            .cursor(Cursor::Pointer)
            .help("Remove from queue".to_string())
            .child(rune::icon(&icons::CLOSE, 12.0).color(muted()))
            .on_press(move |s: &mut State| s.queue_remove(id))
    });
    let detail = if let Some(st) = stopped {
        let at = crate::queue::clock(st.at);
        let r = st.reason.to_lowercase();
        let why = if st.canceled {
            "stopped"
        } else if r.contains("cover") {
            "cover opened"
        } else if r.contains("usb") || r.contains("no device") {
            "printer disconnected"
        } else {
            "error"
        };
        if st.total > 0 {
            format!("Pass {} of {} · {why} at {at}", st.done, st.total)
        } else {
            format!("Couldn't start · {at}")
        }
    } else {
        use_text(s, j)
    };
    let mut card = col()
        .key(format!("queue-job-{id}"))
        .w_full()
        .padding(12.0)
        .radius(10.0)
        .fill(c(card_fill))
        .border(1.0, c(card_edge))
        .child(
            row()
                .w_full()
                .gap(10.0)
                .center_y()
                .child(grip)
                .child(thumb(j.thumb.as_ref(), 34.0, 64.0))
                .child(
                    col()
                        .grow(1.0)
                        .shrink()
                        .min_w(0.0)
                        .gap(3.0)
                        .child(name)
                        .child(small(meta))
                        .child(small(detail).color(if stopped.is_some() {
                            c(0xc9b0ad)
                        } else {
                            muted()
                        })),
                )
                .child(the_tag)
                .children(remove),
        );
    if let Some((_, dy)) = q.ui.drag.filter(|(d, _)| *d == id) {
        let _ = dy;
        card = card.border(1.0, blue());
    }
    if let (Some(a), Some(p)) = (active, s.print_flow.printing())
        && a.printing
    {
        let f = p.done as f32 / p.total.max(1) as f32;
        let left = j.info.est.secs * (1.0 - f as f64);
        card = card.child(
            col()
                .w_full()
                .pt(10.0)
                .gap(6.0)
                .child(
                    el().w_full()
                        .h(5.0)
                        .radius(3.0)
                        .fill(c(0x0e1013))
                        .clip_rounded(3.0)
                        .child(el().w(((PANEL_W - 50.0) * f).max(0.0)).h(5.0).fill(blue())),
                )
                .child(
                    row()
                        .w_full()
                        .child(small(format!("Pass {} of {}", p.done, p.total)))
                        .child(el().grow(1.0))
                        .child(small(format!("≈ {} left", fmt_min(left)))),
                ),
        );
    }
    card
}

/// Pause before each job: the queue waits here for "Start job".
fn before_job_card(j: &QueueJob) -> El {
    row()
        .key("queue-before-job")
        .w_full()
        .gap(10.0)
        .padding(12.0)
        .radius(10.0)
        .fill(c(0x1b2433))
        .border(1.0, c(0x2f4a70))
        .center_y()
        .child(rune::icon(&icons::PAUSE, 16.0).color(c(0xcfe4ff)))
        .child(
            col()
                .grow(1.0)
                .shrink()
                .min_w(0.0)
                .gap(2.0)
                .child(
                    text("Waiting before the next job")
                        .font(TITLE)
                        .color(c(0xcfe4ff)),
                )
                .child(
                    text(format!(
                        "Load the film for “{}”, then start it.",
                        j.info.name
                    ))
                    .font(type_::LABEL)
                    .color(muted())
                    .w_full()
                    .wrap(),
                ),
        )
        .child(pill("queue-start-job", "Start job", true, |s| {
            s.queue_release_next()
        }))
}

/// Not enough film: the warning before it happens, or the hold.
fn film_card(s: &State, hold: Option<&Hold>) -> Option<El> {
    let q = &s.jobs;
    let name = |id: JobId| q.job(id).map(|j| j.info.name.clone()).unwrap_or_default();
    let (title, body) = match hold {
        Some(Hold::FilmLow {
            job,
            need_m,
            left_m,
        }) => (
            "Paused: not enough film".to_string(),
            format!(
                "“{}” needs {need_m:.1} m; about {left_m:.1} m is left on the roll. Load a new \
                 roll to go on.",
                name(*job)
            ),
        ),
        _ => {
            let (job, need, left) = q.film_short()?;
            (
                "Not enough film for the whole queue".to_string(),
                format!(
                    "The queue needs {need:.1} m; about {left:.1} m is left on the roll. The \
                     queue will pause before “{}” so you can load a new roll.",
                    name(job)
                ),
            )
        }
    };
    Some(
        row()
            .key("queue-film")
            .w_full()
            .gap(10.0)
            .padding(12.0)
            .radius(10.0)
            .fill(c(0x2a2618))
            .border(1.0, c(0x5a4e2a))
            .child(
                col()
                    .pt(1.0)
                    .child(rune::icon(&icons::WARN, 16.0).color(c(0xe5b94e))),
            )
            .child(
                col()
                    .grow(1.0)
                    .shrink()
                    .min_w(0.0)
                    .gap(3.0)
                    .child(text(title).font(TITLE).color(c(0xf3d68a)))
                    .child(
                        text(body)
                            .font(TextStyle::new(12.0, 400.0).lh(17.0))
                            .color(c(0xd8c48e))
                            .w_full()
                            .wrap(),
                    )
                    .children(q.film_roll_m.map(|m| {
                        text("I loaded a new roll")
                            .key("queue-new-roll")
                            .role("button")
                            .font(TextStyle::new(12.0, 600.0))
                            .color(blue())
                            .cursor(Cursor::Pointer)
                            .help(format!("The film left goes back to {m:.0} m"))
                            .pt(4.0)
                            .on_press(|s: &mut State| s.queue_new_roll())
                    })),
            ),
    )
}

fn settings_card(s: &State, k: &Kit) -> El {
    let q = &s.jobs;
    let between = view_kit::Segmented::new(
        "queue-between",
        &["Cut", "20 mm gap"],
        Some(match q.between {
            crate::queue::Between::Cut => 0,
            crate::queue::Between::Gap => 1,
        }),
        |s: &mut State, i| {
            s.jobs.between = if i == 0 {
                crate::queue::Between::Cut
            } else {
                crate::queue::Between::Gap
            };
            s.jobs.save();
        },
    )
    .help(0, "The automatic cutter cuts the film after each job")
    .help(1, "20 mm of blank film after each job, no cut")
    .build();
    let film = NumberField::new(&q.ui.film_field)
        .label("Film left on the roll")
        .placeholder("—")
        .suffix("m")
        .range(0.0..=10_000.0)
        .step(1.0)
        .decimals(1)
        .text_style(view_kit::BODY)
        .height(view_kit::CONTROL_H)
        .on_edit(|s: &mut State| &mut s.jobs.ui.film_field)
        .on_commit(|s: &mut State, v| s.queue_set_film(v))
        .build(k)
        .w(86.0)
        .key("queue-film-left");
    let line_row = |name: &str, ctl: El| {
        row()
            .w_full()
            .min_h(26.0)
            .gap(10.0)
            .center_y()
            .child(
                text(name.to_string())
                    .font(TextStyle::new(13.0, 400.0))
                    .color(txt())
                    .grow(1.0),
            )
            .child(ctl)
    };
    col()
        .key("queue-settings")
        .w_full()
        .mt(4.0)
        .gap(10.0)
        .padding(12.0)
        .radius(10.0)
        .fill(card_bg())
        .border(1.0, card_line())
        .child(line_row("Between jobs", col().w(160.0).child(between)))
        .child(view_kit::switch_row(
            k,
            "queue-pause-each",
            "Pause before each job",
            Some("Wait for you before every job (to load film or check the last print)"),
            q.pause_each,
            |s: &mut State| {
                s.jobs.pause_each = !s.jobs.pause_each;
                s.jobs.save();
            },
        ))
        .child(line_row("Film left on the roll", film).help(
            "The queue warns when its jobs need more film, and pauses before a job that won't fit"
                .to_string(),
        ))
}

// ── history ───────────────────────────────────────────────────────────

fn history_tab(s: &State, k: &Kit) -> El {
    let q = &s.jobs;
    let search = TextInput::new(&q.ui.search)
        .placeholder("Search by name or design")
        .label("Search history")
        .on_edit(|s: &mut State| &mut s.jobs.ui.search)
        .width(None)
        .build(k)
        .w_full()
        .key("history-search");
    let entries = q.search(&q.ui.search.text);
    let now = crate::queue::now_ms();
    let mut list = col().w_full().gap(6.0).px(14.0).pb(14.0);
    let mut day = String::new();
    if entries.is_empty() {
        list = list.child(
            col().w_full().py(24.0).center().child(
                text(if q.history.is_empty() {
                    "No printed jobs yet"
                } else {
                    "Nothing matches"
                })
                .font(TITLE)
                .color(muted()),
            ),
        );
    }
    for e in entries {
        let d = crate::queue::day_label(e.ended, now);
        if d != day {
            list = list.child(
                text(d.to_uppercase())
                    .font(view_kit::GROUP)
                    .color(c(0x8a919d))
                    .pt(10.0)
                    .pb(4.0)
                    .px(2.0),
            );
            day = d;
        }
        list = list.child(history_card(s, e));
    }
    let week = q.history_totals(crate::queue::week_start(now));
    let footer = row()
        .w_full()
        .gap(12.0)
        .px(14.0)
        .py(12.0)
        .center_y()
        .border_sides([1.0, 0.0, 0.0, 0.0], line())
        .child(
            small(format!(
                "This week: {} {} · {:.1} m film · {} ink · {}",
                week.jobs,
                if week.jobs == 1 { "job" } else { "jobs" },
                week.film_mm / 1000.0,
                cost::fmt_ml(week.ink_ml),
                s.prices.money(week.cost)
            ))
            .max_lines(2)
            .wrap()
            .grow(1.0)
            .shrink(),
        )
        .child({
            let on = !q.history.is_empty();
            let b = pill("history-clear", "Clear history…", false, |s| {
                s.jobs.ui.confirm = Some(Confirm::ClearHistory)
            });
            if on { b } else { b.disabled(true) }
        });
    col()
        .w_full()
        .grow(1.0)
        .shrink()
        .min_h(0.0)
        .child(col().w_full().px(14.0).py(12.0).child(search))
        .child(
            col()
                .w_full()
                .grow(1.0)
                .shrink()
                .min_h(0.0)
                .scroll(ScrollSpec {
                    stick_bottom: false,
                })
                .child(list),
        )
        .child(footer)
}

fn history_card(s: &State, e: &HistoryEntry) -> El {
    let id = e.info.id;
    let meta = format!(
        "{} · {} · {}",
        crate::queue::clock(e.ended),
        size_text(s, e.info.width_mm, e.info.length_mm),
        e.info.speed_text()
    );
    let meta = meta.replace(" · bidirectional", "");
    let status = e.status_text(|v| s.prices.money(v));
    let status_col = match e.outcome {
        Outcome::Printed => muted(),
        _ => c(0xe5b94e),
    };
    row()
        .key(format!("history-{id}"))
        .w_full()
        .gap(12.0)
        .padding(10.0)
        .radius(10.0)
        .center_y()
        .fill(card_bg())
        .border(1.0, card_line())
        .child(thumb(e.thumb.as_ref(), 30.0, 56.0))
        .child(
            col()
                .grow(1.0)
                .shrink()
                .min_w(0.0)
                .gap(3.0)
                .child(
                    text(e.info.name.clone())
                        .font(TextStyle::new(13.5, 600.0))
                        .color(txt())
                        .max_lines(1),
                )
                .child(small(meta))
                .child(small(status).color(status_col).max_lines(2).w_full().wrap()),
        )
        .child(
            col()
                .gap(6.0)
                .w(76.0)
                .child(
                    pill(
                        &format!("history-reprint-{id}"),
                        "Reprint",
                        true,
                        move |s| s.reprint(id),
                    )
                    .w_full(),
                )
                .child(
                    row()
                        .key(format!("history-open-{id}"))
                        .role("button")
                        .label("Open as the current sheet")
                        .focusable(true)
                        .w_full()
                        .h(28.0)
                        .radius(7.0)
                        .center()
                        .border(1.0, c(0x3a404c))
                        .hover(c(0x23272f))
                        .cursor(Cursor::Pointer)
                        .help("Open this job's sheet to edit it".to_string())
                        .child(
                            text("Open")
                                .font(TextStyle::new(12.0, 400.0))
                                .color(c(0xc9cdd4)),
                        )
                        .on_press(move |s: &mut State, tx: &mut Tx| s.open_history(id, tx)),
                ),
        )
        .child(
            col().h(56.0).child(
                row()
                    .key(format!("history-remove-{id}"))
                    .role("button")
                    .label("Remove from history")
                    .focusable(true)
                    .size(24.0, 24.0)
                    .radius(6.0)
                    .center()
                    .hover(c(0x262b35))
                    .cursor(Cursor::Pointer)
                    .help("Remove from history".to_string())
                    .child(rune::icon(&icons::TRASH, 14.0).color(muted()))
                    .on_press(move |s: &mut State| s.remove_history(id)),
            ),
        )
}

// ── dialogs ───────────────────────────────────────────────────────────

pub fn dialogs(s: &State, k: &Kit, layer: &mut Vec<El>) {
    if let Some(cf) = s.jobs.ui.confirm {
        let (key, title, body, go): (&str, &str, String, &str) = match cf {
            Confirm::ClearQueue => {
                let n = s.jobs.waiting_count();
                (
                    "queue-clear-confirm",
                    "Clear the queue?",
                    format!(
                        "{n} waiting {} will be removed. A job printing now keeps printing.",
                        if n == 1 { "job" } else { "jobs" }
                    ),
                    "Clear queue",
                )
            }
            Confirm::ClearHistory => {
                let n = s.jobs.history.len();
                (
                    "history-clear-confirm",
                    "Clear the print history?",
                    format!(
                        "{n} printed {} and their saved sheets will be removed. Jobs in the \
                         queue stay.",
                        if n == 1 { "job" } else { "jobs" }
                    ),
                    "Clear history",
                )
            }
        };
        let actions = row()
            .w_full()
            .px(16.0)
            .py(12.0)
            .gap(8.0)
            .justify_end()
            .child(
                Button::new("Cancel")
                    .variant(ButtonVariant::Ghost)
                    .on_press(|s: &mut State| s.jobs.ui.confirm = None)
                    .build(k),
            )
            .child(
                Button::new(go)
                    .variant(ButtonVariant::Danger)
                    .on_press(move |s: &mut State| match cf {
                        Confirm::ClearQueue => s.queue_clear(),
                        Confirm::ClearHistory => s.clear_history(),
                    })
                    .build(k)
                    .key(format!("{key}-go")),
            );
        Dialog::new(key, title)
            .width(440.0)
            .fit()
            .body_padded(true)
            .open(true)
            .on_close(|s: &mut State| s.jobs.ui.confirm = None)
            .child(text(body).font(type_::BODY).color(txt()).w_full().wrap())
            .footer(actions)
            .build(k, layer);
    }
    if s.jobs.ui.copies_open {
        let n = s
            .jobs
            .ui
            .copies_field
            .value()
            .unwrap_or(2.0)
            .round()
            .clamp(1.0, 99.0) as usize;
        let field = NumberField::new(&s.jobs.ui.copies_field)
            .label("Copies")
            .range(1.0..=99.0)
            .step(1.0)
            .decimals(0)
            .text_style(view_kit::BODY)
            .height(view_kit::CONTROL_H)
            .on_edit(|s: &mut State| &mut s.jobs.ui.copies_field)
            .on_commit(|s: &mut State, v| {
                s.jobs
                    .ui
                    .copies_field
                    .set_value(v.map(|v| v.round().clamp(1.0, 99.0)))
            })
            .build(k)
            .w(90.0)
            .key("queue-copies-field");
        let actions = row()
            .w_full()
            .px(16.0)
            .py(12.0)
            .gap(8.0)
            .justify_end()
            .child(
                Button::new("Cancel")
                    .variant(ButtonVariant::Ghost)
                    .on_press(|s: &mut State| s.jobs.ui.copies_open = false)
                    .build(k),
            )
            .child(
                Button::new(format!("Add {n} {}", if n == 1 { "job" } else { "jobs" }))
                    .variant(ButtonVariant::Contrast)
                    .on_press(move |s: &mut State| s.add_copies_to_queue(n))
                    .build(k)
                    .key("queue-copies-go"),
            );
        Dialog::new("queue-copies", "Add copies of this sheet to the queue")
            .description("Each copy is its own job: the sheet prints, then the next copy.")
            .width(440.0)
            .fit()
            .body_padded(true)
            .open(true)
            .on_close(|s: &mut State| s.jobs.ui.copies_open = false)
            .child(
                row()
                    .w_full()
                    .gap(12.0)
                    .center_y()
                    .child(text("Copies").font(type_::BODY).color(txt()).grow(1.0))
                    .child(field),
            )
            .footer(actions)
            .build(k, layer);
    }
}

impl State {
    pub fn start_rename(&mut self, id: JobId) {
        if let Some(j) = self.jobs.job(id) {
            self.jobs.ui.renaming = Some((id, rune::TextEdit::new(&j.info.name)));
        }
    }

    pub fn commit_rename(&mut self) {
        if let Some((id, edit)) = self.jobs.ui.renaming.take() {
            self.jobs.rename(id, &edit.text);
            self.jobs.save();
        }
    }
}
