//! Settings › Printers › Maintenance: the Scheduled maintenance card (its
//! schedules and their editor) and the Maintenance history card. The
//! scheduler itself is [`crate::schedule`].

use rune::tok::type_;
use rune::{El, col, el, row, text};
use rune_kit::{Button, ButtonVariant, ControlSize, Kit, Select, SelectAppearance};

use crate::State;
use crate::schedule::{
    self, DAY_NAMES, EVERY_HOURS_CHOICES, FEED_MM_CHOICES, IDLE_HOURS_CHOICES, MAX_STEPS,
    MAX_TIMES, Phase, SKIP_AFTER_PRINT_CHOICES, Schedule, Step, WAIT_BUSY_CHOICES, When,
};
use crate::view::{c, muted, txt};
use crate::view_kit::{BODY, CAPTION, GROUP, Segmented};
use crate::view_prefs::{card, card_note, card_title, ghost, setting, switch, toggle_select};

/// The time selects' keys (Settings keeps one open select by key).
const TIME_KEYS: [&str; MAX_TIMES] = [
    "sched-time-0",
    "sched-time-1",
    "sched-time-2",
    "sched-time-3",
    "sched-time-4",
    "sched-time-5",
];
/// The most schedules.
const MAX_SCHEDULES: usize = 4;

fn green() -> rune::Color {
    c(0x4cc38a)
}
fn amber() -> rune::Color {
    c(0xe5b94e)
}
fn red() -> rune::Color {
    c(0xffb3a8)
}

/// Every 30 minutes of the day, as the time select lists them.
fn time_names() -> Vec<String> {
    (0..48).map(|i| schedule::fmt_minutes(i * 30)).collect()
}

fn small(k: &Kit, t: &str, key: String, on: bool, f: impl Fn(&mut State) + 'static) -> El {
    Button::new(t.to_string())
        .variant(if on {
            ButtonVariant::Submit
        } else {
            ButtonVariant::Outline
        })
        .control_size(ControlSize::Small)
        .on_press(f)
        .build(k)
        .key(key)
}

fn group(t: &str) -> El {
    text(t.to_uppercase()).font(GROUP).color(muted())
}

/// The Scheduled maintenance card.
/// `extra`: more rows for the group (keep awake, the first-connect offer).
pub fn cards(s: &State, k: &Kit, layer: &mut Vec<El>, extra: Vec<El>) -> Vec<El> {
    let p = &s.prefs.prefs;
    let on = p.maint_schedule_on;
    let mut rows = vec![setting(
        "Run maintenance on a schedule",
        "A head clean, a nozzle check and a film feed at set times, even overnight.",
        switch(
            k,
            "sched-on",
            "Scheduled maintenance",
            on,
            move |s: &mut State| s.set_schedule_on(!on),
        ),
    )];
    if on {
        let now = chrono::Local::now();
        let running = matches!(s.sched, Phase::Running { .. });
        for (i, sc) in p.maint_schedules.iter().enumerate() {
            rows.push(schedule_row(s, k, i, sc, &now, running));
            if s.sched_edit == Some(i) {
                rows.push(editor(s, k, layer, i, sc));
            }
        }
        if p.maint_schedules.len() < MAX_SCHEDULES {
            rows.push(row().w_full().px(12.0).py(6.0).child(ghost(
                k,
                "+ Add schedule",
                "sched-add",
                |s: &mut State| s.add_schedule(),
            )));
        }
    }
    rows.extend(extra);
    if on {
        rows.push(card_note(
            "Runs only when the printer is on and idle, and OpenDTF is running; a run missed \
             while the computer slept runs within 6 hours. Every run ends with Home & cap.",
        ));
    }
    vec![card(Some(card_title("Scheduled maintenance")), rows)]
}

fn schedule_row(
    s: &State,
    k: &Kit,
    i: usize,
    sc: &Schedule,
    now: &chrono::DateTime<chrono::Local>,
    running: bool,
) -> El {
    let editing = s.sched_edit == Some(i);
    let next = if !sc.on {
        "Off".to_string()
    } else if let Phase::Running { idx, .. } = &s.sched
        && *idx == i
    {
        "Running now".to_string()
    } else if let Phase::Waiting { idx, .. } | Phase::HeadsUp { idx, .. } = &s.sched
        && *idx == i
    {
        "Due now: waiting for the printer".to_string()
    } else {
        match (&sc.when, sc.next(now)) {
            (When::Idle { .. }, _) => "When the printer has been idle long enough".to_string(),
            (_, Some(t)) => format!("Next: {}", schedule::fmt_when(&t, now)),
            (_, None) => "Not scheduled (no steps or days)".to_string(),
        }
    };
    let ready = s.manual_ready().is_ok() && !running;
    let mut run = Button::new("Run now")
        .variant(ButtonVariant::Ghost)
        .control_size(ControlSize::Small);
    if ready && !sc.steps.is_empty() {
        run = run.on_press(move |s: &mut State| s.run_schedule_now(i));
    } else {
        run = run.disabled(true);
        if let Err(e) = s.manual_ready() {
            run = run.help(e.to_string());
        }
    }
    let sc_on = sc.on;
    row()
        .key(format!("sched-row-{i}"))
        .w_full()
        .px(18.0)
        .py(12.0)
        .gap(14.0)
        .center_y()
        .child(
            col()
                .grow(1.0)
                .shrink()
                .min_w(0.0)
                .gap(3.0)
                .child(
                    text(sc.summary())
                        .font(type_::LABEL)
                        .color(txt())
                        .key(format!("sched-summary-{i}")),
                )
                .child(
                    text(sc.steps_line())
                        .font(CAPTION)
                        .color(txt())
                        .w_full()
                        .wrap(),
                )
                .child(
                    row()
                        .gap(8.0)
                        .center_y()
                        .child(
                            text(next)
                                .font(CAPTION)
                                .color(muted())
                                .key(format!("sched-next-{i}")),
                        )
                        .children((sc.on && s.sched_paused(i)).then(|| {
                            row()
                                .key(format!("sched-paused-{i}"))
                                .px(8.0)
                                .py(1.0)
                                .radius(999.0)
                                .fill(c(0x3a3220))
                                .help(
                                    "Its cleanings would fill the waste bottle past the pause \
                                     level. Empty it, then choose I emptied the waste bottle…"
                                        .to_string(),
                                )
                                .child(
                                    text("Paused: waste bottle almost full".to_string())
                                        .font(CAPTION)
                                        .color(c(0xf3d68a)),
                                )
                        })),
                ),
        )
        .child(run.build(k).key(format!("sched-run-{i}")))
        .child(
            Button::new(if editing { "Done" } else { "Edit…" })
                .variant(ButtonVariant::Outline)
                .control_size(ControlSize::Small)
                .on_press(move |s: &mut State| {
                    s.prefs.select = None;
                    s.sched_edit = if editing { None } else { Some(i) };
                })
                .build(k)
                .key(format!("sched-edit-{i}")),
        )
        .child(switch(
            k,
            &format!("sched-on-{i}"),
            "This schedule",
            sc_on,
            move |s: &mut State| s.edit_schedule(i, |sc| sc.on = !sc_on),
        ))
}

/// The open schedule's editor, under its row.
fn editor(s: &State, k: &Kit, layer: &mut Vec<El>, i: usize, sc: &Schedule) -> El {
    let mode = match sc.when {
        When::Times { .. } => 0,
        When::Every { .. } => 1,
        When::Idle { .. } => 2,
    };
    let when_seg = Segmented::new(
        format!("sched-when-{i}"),
        &["At set times", "Every few hours", "After idle"],
        Some(mode),
        move |s: &mut State, m| {
            s.edit_schedule(i, |sc| {
                sc.when = match m {
                    0 => When::Times {
                        minutes: vec![60, 13 * 60],
                    },
                    1 => When::Every { hours: 12 },
                    _ => When::Idle { hours: 4 },
                }
            })
        },
    )
    .build()
    .w(420.0);

    // When: the times, the hours.
    let mut when_rows = row().w_full().gap(8.0).center_y().flex_wrap();
    match &sc.when {
        When::Times { minutes } => {
            let names = time_names();
            for (t, m) in minutes.iter().enumerate().take(MAX_TIMES) {
                let key = TIME_KEYS[t];
                let cur = schedule::fmt_minutes(*m);
                let sel = Select::new(key, &names)
                    .label(format!("Time {}", t + 1))
                    .appearance(SelectAppearance::Field)
                    .width(130.0)
                    .current(Some(cur.as_str()))
                    .open(s.prefs.select == Some(key))
                    .on_toggle(move |s: &mut State| toggle_select(s, key))
                    .on_close(|s: &mut State| s.prefs.select = None)
                    .on_choose(move |s: &mut State, v: &str, _| {
                        s.prefs.select = None;
                        if let Some(h) = time_names().iter().position(|n| n == v) {
                            s.edit_schedule(i, |sc| {
                                if let When::Times { minutes } = &mut sc.when
                                    && let Some(m) = minutes.get_mut(t)
                                {
                                    *m = (h * 30) as u16;
                                }
                            })
                        }
                    })
                    .build(k, layer);
                let mut chip = row().gap(2.0).center_y().child(sel);
                if minutes.len() > 1 {
                    chip = chip.child(
                        Button::new("×")
                            .variant(ButtonVariant::Ghost)
                            .control_size(ControlSize::Small)
                            .help(format!("Remove {cur}"))
                            .on_press(move |s: &mut State| {
                                s.prefs.select = None;
                                s.edit_schedule(i, |sc| {
                                    if let When::Times { minutes } = &mut sc.when
                                        && minutes.len() > 1
                                    {
                                        minutes.remove(t);
                                    }
                                })
                            })
                            .build(k)
                            .label(format!("Remove {cur}"))
                            .key(format!("sched-time-remove-{i}-{t}")),
                    );
                }
                when_rows = when_rows.child(chip);
            }
            if minutes.len() < MAX_TIMES {
                when_rows = when_rows.child(ghost(
                    k,
                    "+ Add time",
                    &format!("sched-time-add-{i}"),
                    move |s: &mut State| {
                        s.edit_schedule(i, |sc| {
                            if let When::Times { minutes } = &mut sc.when {
                                let last = minutes.last().copied().unwrap_or(0);
                                minutes.push((last + 6 * 60) % (24 * 60));
                            }
                        })
                    },
                ));
            }
        }
        When::Every { hours } | When::Idle { hours } => {
            let every = matches!(sc.when, When::Every { .. });
            let choices: &[u32] = if every {
                &EVERY_HOURS_CHOICES
            } else {
                &IDLE_HOURS_CHOICES
            };
            let names: Vec<String> = choices.iter().map(|h| format!("{h} h")).collect();
            let names: Vec<&str> = names.iter().map(|n| n.as_str()).collect();
            let picked = choices.iter().position(|h| h == hours);
            let choices = choices.to_vec();
            when_rows = when_rows.child(
                Segmented::new(
                    format!("sched-hours-{i}"),
                    &names,
                    picked,
                    move |s: &mut State, j| {
                        let h = choices[j.min(choices.len() - 1)];
                        s.edit_schedule(i, |sc| {
                            sc.when = if every {
                                When::Every { hours: h }
                            } else {
                                When::Idle { hours: h }
                            }
                        })
                    },
                )
                .build()
                .w(340.0),
            );
            when_rows = when_rows.child(
                text(if every {
                    "since the last run"
                } else {
                    "with no print or maintenance"
                })
                .font(CAPTION)
                .color(muted()),
            );
        }
    }

    // Days.
    let mut days = row().gap(4.0).center_y();
    for (d, name) in DAY_NAMES.iter().enumerate() {
        let on = sc.days[d];
        days = days.child(
            small(
                k,
                name,
                format!("sched-day-{i}-{d}"),
                on,
                move |s: &mut State| s.edit_schedule(i, |sc| sc.days[d] = !on),
            )
            .w(46.0),
        );
    }

    // Steps, in order.
    let mut steps = col().w_full().gap(4.0);
    let n = sc.steps.len();
    for (j, st) in sc.steps.iter().enumerate() {
        let mut r = row()
            .key(format!("sched-step-{i}-{j}"))
            .w_full()
            .px(10.0)
            .py(6.0)
            .gap(10.0)
            .center_y()
            .radius(7.0)
            .fill(c(0x16181d))
            .border(1.0, c(0x2c313b))
            .child(
                text(format!("{}", j + 1))
                    .font(crate::view_kit::NUM)
                    .color(muted())
                    .w(16.0),
            )
            .child(
                text(match st {
                    Step::Clean | Step::StrongClean => "Head clean".to_string(),
                    Step::NozzleCheck => "Nozzle check".to_string(),
                    Step::Feed { .. } => "Feed film".to_string(),
                })
                .font(BODY)
                .color(txt())
                .grow(1.0)
                .shrink()
                .min_w(0.0),
            );
        match *st {
            Step::Clean | Step::StrongClean => {
                r = r.child(
                    Segmented::new(
                        format!("sched-clean-{i}-{j}"),
                        &["Normal", "Strong"],
                        Some((*st == Step::StrongClean) as usize),
                        move |s: &mut State, v| {
                            s.edit_schedule(i, |sc| {
                                if let Some(x) = sc.steps.get_mut(j) {
                                    *x = if v == 1 {
                                        Step::StrongClean
                                    } else {
                                        Step::Clean
                                    };
                                }
                            })
                        },
                    )
                    .accent(1)
                    .help(0, "Head cleaning (≈ 40 s)")
                    .help(1, "Power flush, then a head cleaning: much more ink")
                    .build()
                    .w(170.0),
                );
            }
            Step::NozzleCheck => {
                r = r.child(
                    text("prints one pass".to_string())
                        .font(CAPTION)
                        .color(muted()),
                );
            }
            Step::Feed { mm } => {
                let names: Vec<String> =
                    FEED_MM_CHOICES.iter().map(|m| format!("{m} mm")).collect();
                let names: Vec<&str> = names.iter().map(|n| n.as_str()).collect();
                r = r.child(
                    Segmented::new(
                        format!("sched-feed-{i}-{j}"),
                        &names,
                        FEED_MM_CHOICES.iter().position(|m| *m == mm),
                        move |s: &mut State, v| {
                            let mm = FEED_MM_CHOICES[v.min(FEED_MM_CHOICES.len() - 1)];
                            s.edit_schedule(i, |sc| {
                                if let Some(x) = sc.steps.get_mut(j) {
                                    *x = Step::Feed { mm };
                                }
                            })
                        },
                    )
                    .build()
                    .w(240.0),
                );
            }
        }
        let mv = |label: &str, key: String, to: Option<usize>| {
            let mut b = Button::new(label.to_string())
                .variant(ButtonVariant::Ghost)
                .control_size(ControlSize::Small);
            match to {
                Some(to) => {
                    b = b.on_press(move |s: &mut State| {
                        s.edit_schedule(i, |sc| sc.steps.swap(j, to))
                    })
                }
                None => b = b.disabled(true),
            }
            b.build(k).key(key)
        };
        r = r
            .child(mv(
                "↑",
                format!("sched-step-up-{i}-{j}"),
                (j > 0).then(|| j - 1),
            ))
            .child(mv(
                "↓",
                format!("sched-step-down-{i}-{j}"),
                (j + 1 < n).then_some(j + 1),
            ))
            .child(
                Button::new("×")
                    .variant(ButtonVariant::Ghost)
                    .control_size(ControlSize::Small)
                    .help("Remove this step")
                    .on_press(move |s: &mut State| {
                        s.edit_schedule(i, |sc| {
                            if j < sc.steps.len() {
                                sc.steps.remove(j);
                            }
                        })
                    })
                    .build(k)
                    .label("Remove this step")
                    .key(format!("sched-step-remove-{i}-{j}")),
            );
        steps = steps.child(r);
    }
    steps = steps.child(
        row()
            .w_full()
            .px(10.0)
            .py(4.0)
            .gap(10.0)
            .center_y()
            .child(
                text(format!("{} · Home & cap", n + 1))
                    .font(CAPTION)
                    .color(muted()),
            )
            .child(
                text("always last: the head ends capped".to_string())
                    .font(CAPTION)
                    .color(muted()),
            ),
    );
    let mut add = row()
        .gap(6.0)
        .center_y()
        .child(text("Add step:".to_string()).font(CAPTION).color(muted()));
    if n < MAX_STEPS {
        for (label, step, key) in [
            ("Head clean", Step::Clean, "clean"),
            ("Nozzle check", Step::NozzleCheck, "nozzle"),
            ("Feed film", Step::Feed { mm: 100 }, "feed"),
        ] {
            add = add.child(ghost(
                k,
                label,
                &format!("sched-step-add-{key}-{i}"),
                move |s: &mut State| s.edit_schedule(i, |sc| sc.steps.push(step)),
            ));
        }
    } else {
        add = add.child(
            text(format!("at most {MAX_STEPS} steps"))
                .font(CAPTION)
                .color(muted()),
        );
    }

    // If the printer is busy.
    let mins = |m: u32| -> String {
        match m {
            0 => "Never".into(),
            m if m % 60 == 0 => format!("{} h", m / 60),
            m => format!("{m} min"),
        }
    };
    let wait_names: Vec<String> = WAIT_BUSY_CHOICES.iter().map(|m| mins(*m)).collect();
    let wait_names: Vec<&str> = wait_names.iter().map(|n| n.as_str()).collect();
    let skip_names: Vec<String> = SKIP_AFTER_PRINT_CHOICES.iter().map(|m| mins(*m)).collect();
    let skip_names: Vec<&str> = skip_names.iter().map(|n| n.as_str()).collect();
    let wait = Segmented::new(
        format!("sched-wait-{i}"),
        &wait_names,
        WAIT_BUSY_CHOICES
            .iter()
            .position(|m| *m == sc.wait_busy_min),
        move |s: &mut State, v| {
            s.edit_schedule(i, |sc| {
                sc.wait_busy_min = WAIT_BUSY_CHOICES[v.min(WAIT_BUSY_CHOICES.len() - 1)]
            })
        },
    )
    .build()
    .w(260.0);
    let skip = Segmented::new(
        format!("sched-skip-{i}"),
        &skip_names,
        SKIP_AFTER_PRINT_CHOICES
            .iter()
            .position(|m| *m == sc.skip_after_print_min),
        move |s: &mut State, v| {
            s.edit_schedule(i, |sc| {
                sc.skip_after_print_min =
                    SKIP_AFTER_PRINT_CHOICES[v.min(SKIP_AFTER_PRINT_CHOICES.len() - 1)]
            })
        },
    )
    .build()
    .w(260.0);
    let heads_up = sc.heads_up;

    col()
        .key(format!("sched-editor-{i}"))
        .w_full()
        .px(18.0)
        .py(14.0)
        .gap(12.0)
        .fill(c(0x191c22))
        .child(group("When"))
        .child(when_seg)
        .child(when_rows)
        .child(days)
        .child(el().h(4.0))
        .child(group("Steps, in order"))
        .child(steps)
        .child(add)
        .child(el().h(4.0))
        .child(group("If the printer is busy"))
        .child(setting_inline(
            "Wait for a busy or switched-off printer, then skip",
            wait,
        ))
        .child(setting_inline(
            "Skip right after a print ended in the last",
            skip,
        ))
        .child(setting_inline(
            "A 60-second heads-up first, with Skip and Run now",
            switch(
                k,
                &format!("sched-headsup-{i}"),
                "Heads-up first",
                heads_up,
                move |s: &mut State| s.edit_schedule(i, |sc| sc.heads_up = !heads_up),
            ),
        ))
        .child(
            row().w_full().child(el().grow(1.0)).child(
                Button::new("Remove schedule")
                    .variant(ButtonVariant::Ghost)
                    .control_size(ControlSize::Small)
                    .on_press(move |s: &mut State| s.remove_schedule(i))
                    .build(k)
                    .key(format!("sched-remove-{i}")),
            ),
        )
}

fn setting_inline(name: &str, control: El) -> El {
    row()
        .w_full()
        .gap(16.0)
        .center_y()
        .child(
            text(name.to_string())
                .font(BODY)
                .color(txt())
                .grow(1.0)
                .shrink()
                .min_w(0.0)
                .wrap(),
        )
        .child(control)
}

/// The Maintenance history card: the newest runs.
pub fn history(s: &State, k: &Kit) -> El {
    const SHOW: usize = 8;
    let h = &s.prefs.prefs.maint_history;
    let now = chrono::Local::now();
    let mut rows = Vec::new();
    if h.is_empty() {
        rows.push(card_note(
            "Nothing yet. Scheduled runs and Printer-menu cleanings and nozzle checks are \
             listed here for 90 days, and included in the support bundle.",
        ));
    } else {
        for (j, e) in h.iter().take(SHOW).enumerate() {
            let when = chrono::TimeZone::timestamp_opt(&chrono::Local, e.at, 0)
                .single()
                .map_or_else(String::new, |t| schedule::fmt_when(&t, &now));
            let color = if e.outcome.good() {
                green()
            } else if e.outcome == schedule::Outcome::Failed {
                red()
            } else {
                amber()
            };
            let waste = e.outcome == schedule::Outcome::SkippedWaste;
            let label = if waste && !e.note.is_empty() {
                // "Skipped: waste bottle full (≈ 92 %)"
                format!("{} ({})", e.outcome.label(), e.note)
            } else {
                e.outcome.label().to_string()
            };
            let mut result = col()
                .w(190.0)
                .gap(2.0)
                .child(text(label).font(CAPTION).color(color).w_full().wrap());
            if !e.note.is_empty() && !waste {
                result = result.child(
                    text(e.note.clone())
                        .font(CAPTION)
                        .color(muted())
                        .max_lines(2)
                        .wrap(),
                );
            }
            rows.push(
                row()
                    .key(format!("sched-history-{j}"))
                    .w_full()
                    .px(18.0)
                    .py(9.0)
                    .gap(14.0)
                    .center_y()
                    .child(
                        text(when)
                            .font(CAPTION)
                            .color(muted())
                            .w(150.0)
                            .max_lines(1),
                    )
                    .child(
                        text(crate::schedule::history_text(&e.what))
                            .font(BODY)
                            .color(txt())
                            .grow(1.0)
                            .shrink()
                            .min_w(0.0)
                            .max_lines(1),
                    )
                    .child(result),
            );
        }
        let more = h.len().saturating_sub(SHOW);
        rows.push(
            row()
                .w_full()
                .px(18.0)
                .py(8.0)
                .center_y()
                .child(
                    text(if more > 0 {
                        format!(
                            "{more} older in the last 90 days; all of them are in the support bundle."
                        )
                    } else {
                        "Kept for 90 days and included in the support bundle.".to_string()
                    })
                    .font(CAPTION)
                    .color(muted())
                    .grow(1.0)
                    .shrink()
                    .min_w(0.0)
                    .wrap(),
                )
                .child(ghost(k, "Clear", "sched-history-clear", |s: &mut State| {
                    s.clear_maint_history()
                })),
        );
    }
    card(Some(card_title("Maintenance history")), rows)
}
