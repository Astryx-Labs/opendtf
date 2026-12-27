//! Updates in the UI: the status bar's chip and popover ("Update ready",
//! "Update after printing", or "Update available" when a release is only
//! announced), Settings › Updates, the Help → Check for Updates… dialog
//! body, the line in Help → About and "What's new" after an update. See
//! `update.rs` (the check) and `updater.rs` (download and install). Nothing
//! here opens on its own over the user's work, except What's new once after
//! an update.

use rune::tok::type_;
use rune::{Cursor, El, Tx, col, el, row, text};
use rune_kit::{Button, ButtonVariant, ControlSize, Dialog, Kit, Placement, Popover, Progress};

use crate::State;
use crate::update::{self, INSTALL_PS1, Release, Status};
use crate::updater::{self, Block, Stage};
use crate::view::{c, label, muted, txt};
use crate::view_kit::{BODY, CAPTION};
use crate::view_prefs::{card, setting, switch};

/// The repository's releases.
pub const RELEASES_PAGE: &str = crate::support::RELEASES_URL;

fn accent() -> rune::Color {
    c(0x4c8dff)
}
fn green() -> rune::Color {
    c(0x4cc38a)
}
fn amber() -> rune::Color {
    c(0xe5b94e)
}

/// A button that opens `url` in the browser (only when clicked).
fn link_button(k: &Kit, title: &str, key: &str, url: String, variant: ButtonVariant) -> El {
    Button::new(title.to_string())
        .variant(variant)
        .on_press(move |s: &mut State, tx: &mut Tx| {
            if tx.open_url(&url).is_err() {
                s.message = Some(format!("Couldn't open {url}"));
            }
        })
        .build(k)
        .key(key.to_string())
}

/// What's new: the release's notes in the app (`State::preview_whats_new`).
fn whats_new_button(k: &Kit, key: &str, r: &Release) -> El {
    let r = r.clone();
    Button::new("What's new")
        .variant(ButtonVariant::Ghost)
        .on_press(move |s: &mut State, tx: &mut Tx| s.preview_whats_new(&r, tx))
        .build(k)
        .key(key.to_string())
}

fn small_link(k: &Kit, title: &str, key: &str, url: String) -> El {
    Button::new(title.to_string())
        .variant(ButtonVariant::Ghost)
        .control_size(ControlSize::Small)
        .on_press(move |s: &mut State, tx: &mut Tx| {
            if tx.open_url(&url).is_err() {
                s.message = Some(format!("Couldn't open {url}"));
            }
        })
        .build(k)
        .key(key.to_string())
}

/// The status bar's chip: a ready update, or a newer release to download.
pub fn status_chip(s: &State, k: &Kit, layer: &mut Vec<El>) -> Option<El> {
    if let Some(ready) = s.update_ready() {
        return Some(ready_chip(s, k, layer, &ready.release));
    }
    let r = s.update_notice()?;
    let trigger = chip(
        s,
        format!("Update available: OpenDTF {}", r.shown()),
        format!("Update available · {}", r.shown()),
        el().size(7.0, 7.0).radius(3.5).fill(accent()),
    );
    Some(
        Popover::new("update-menu")
            .trigger(trigger)
            .placement(Placement::TopStart)
            .width(340.0)
            .child(available(s, k, &r, true))
            .open(s.update_open)
            .on_close(|s: &mut State| s.update_open = false)
            .build(k, layer),
    )
}

fn chip(s: &State, name: String, shown: String, mark: El) -> El {
    row()
        .key("update-chip")
        .role("button")
        .label(name)
        .focusable(true)
        .gap(6.0)
        .px(8.0)
        .py(3.0)
        .radius(6.0)
        .center_y()
        .fill(if s.update_open {
            c(0x23304a)
        } else {
            c(0x1d2027)
        })
        .hover(c(0x23272f))
        .cursor(Cursor::Pointer)
        .child(mark)
        .child(text(shown).font(type_::LABEL).color(txt()).max_lines(1))
        .on_press(|s: &mut State| s.update_open = !s.update_open)
}

/// "Update ready" (or "Update after printing") and its popover.
fn ready_chip(s: &State, k: &Kit, layer: &mut Vec<El>, r: &Release) -> El {
    let waits = s.update_waits();
    let shown = if waits {
        "Update after printing"
    } else {
        "Update ready"
    };
    let icon =
        rune::icon(&crate::icons::DOWNLOAD, 12.0).color(if waits { amber() } else { accent() });
    let trigger = chip(
        s,
        format!("{shown}: OpenDTF {}", r.shown()),
        shown.to_string(),
        icon,
    );
    let (title, body) = if waits {
        (
            format!("OpenDTF {} will install after printing", r.shown()),
            "Downloaded and signature checked. It installs once the printer is idle and the \
             queue is empty, when you restart or the next time you quit OpenDTF.",
        )
    } else {
        (
            format!("OpenDTF {} is ready to install", r.shown()),
            "Downloaded and signature checked. It installs when you restart, or the next time \
             you quit OpenDTF. Your sheet is saved first.",
        )
    };
    let content = col()
        .w_full()
        .gap(10.0)
        .child(
            text(title)
                .font(type_::LABEL)
                .color(txt())
                .w_full()
                .wrap()
                .key("update-ready-title"),
        )
        .child(label(body).w_full().wrap())
        .child(
            row()
                .w_full()
                .gap(6.0)
                .center_y()
                .child(restart_button(k, waits))
                .child(whats_new_button(k, "update-whats-new", r))
                .child(el().grow(1.0))
                .child(
                    Button::new("Later")
                        .variant(ButtonVariant::Ghost)
                        .on_press(|s: &mut State| s.update_open = false)
                        .build(k)
                        .key("update-later"),
                ),
        );
    Popover::new("update-menu")
        .trigger(trigger)
        .placement(Placement::TopStart)
        .width(360.0)
        .child(content)
        .open(s.update_open)
        .on_close(|s: &mut State| s.update_open = false)
        .build(k, layer)
}

/// Restart to install: unavailable while the printer or the queue is busy.
fn restart_button(k: &Kit, waits: bool) -> El {
    let b = Button::new("Restart to install").variant(ButtonVariant::Contrast);
    let b = if waits {
        b.disabled(true)
    } else {
        b.on_press(|s: &mut State, tx: &mut Tx| s.restart_to_update(tx))
    };
    b.build(k).key("update-restart")
}

/// The release's download for this system (the notice's Download).
fn download_url(r: &Release) -> String {
    let dl = if cfg!(target_os = "macos") {
        r.dmg_url.clone()
    } else if cfg!(windows) {
        r.exe_url.clone()
    } else {
        None
    };
    dl.unwrap_or_else(|| r.html_url.clone())
}

/// What a newer release offers (announced only): what's new, how to get
/// it, skip.
fn available(s: &State, k: &Kit, r: &Release, skip: bool) -> El {
    let mut out = col()
        .w_full()
        .gap(10.0)
        .child(
            text(format!("OpenDTF {} is out", r.shown()))
                .font(type_::LABEL)
                .color(txt()),
        )
        .child(label(format!("You have {}.", s.version_shown())));
    if s.prefs.prefs.check_updates
        && let Some(why) = s.update_notice_reason(r)
    {
        out = out.child(label(why).w_full().wrap().key("update-notice-why"));
    }
    if cfg!(windows) {
        out = out
            .child(label(
                "To update, paste this line in PowerShell. It keeps your settings.",
            ))
            .child(command(k));
    }
    let tag = r.tag.clone();
    out.child(
        row()
            .w_full()
            .gap(6.0)
            .center_y()
            .child(link_button(
                k,
                if cfg!(windows) {
                    "Download installer"
                } else {
                    "Download"
                },
                "update-download",
                download_url(r),
                ButtonVariant::Contrast,
            ))
            .child(whats_new_button(k, "update-whats-new", r))
            .child(el().grow(1.0))
            .children(skip.then(|| {
                Button::new("Skip this version")
                    .variant(ButtonVariant::Ghost)
                    .on_press(move |s: &mut State| s.skip_update(tag.clone()))
                    .build(k)
                    .key("update-skip")
            })),
    )
}

/// The PowerShell update line, with Copy.
fn command(k: &Kit) -> El {
    row()
        .w_full()
        .gap(6.0)
        .center_y()
        .child(
            el().grow(1.0)
                .min_w(0.0)
                .px(8.0)
                .py(6.0)
                .radius(6.0)
                .fill(c(0x15171c))
                .child(
                    text(INSTALL_PS1.to_string())
                        .font(type_::LABEL)
                        .color(txt())
                        .wrap(),
                ),
        )
        .child(
            Button::new("Copy")
                .variant(ButtonVariant::Ghost)
                .on_press(|s: &mut State, tx: &mut Tx| {
                    tx.copy(INSTALL_PS1);
                    s.message = Some("Copied the update command.".into());
                })
                .build(k)
                .key("update-copy"),
        )
}

/// Help → Check for Updates…: the manual check's answer.
pub fn check_body(s: &State, k: &Kit) -> El {
    let line = |t: String| label(t).w_full().wrap();
    if let Some(r) = s.update_ready() {
        return col()
            .w_full()
            .gap(10.0)
            .child(line(format!(
                "OpenDTF {} is downloaded, signature checked and ready to install.",
                r.release.shown()
            )))
            .child(row().gap(6.0).child(restart_button(k, s.update_waits())));
    }
    match update::snapshot().status {
        Status::Idle | Status::Checking => line("Checking GitHub for a newer version…".into()),
        Status::UpToDate => line(format!(
            "You're up to date: OpenDTF {} is the newest release.",
            s.version_shown()
        )),
        Status::Available(r) => available(s, k, &r, false),
        Status::Failed(why) => col()
            .w_full()
            .gap(10.0)
            .child(line(format!("Couldn't check for updates: {why}.")))
            .child(
                Button::new("Try again")
                    .variant(ButtonVariant::Neutral)
                    .on_press(|_: &mut State| update::check())
                    .build(k)
                    .key("update-retry"),
            ),
    }
}

/// Help → About's update line.
pub fn about_line(s: &State) -> El {
    let t = if update::running().is_none() {
        "Development build: no update checks".to_string()
    } else if let Some(r) = s.update_ready() {
        format!("Update ready: {}", r.release.shown())
    } else {
        match update::snapshot().status {
            Status::UpToDate => "You're up to date".to_string(),
            Status::Available(r) => format!("Update available: {}", r.shown()),
            Status::Failed(_) => "Couldn't check for updates".to_string(),
            Status::Checking => "Checking for updates…".to_string(),
            Status::Idle if !s.prefs.prefs.check_updates => {
                "Update checks are off (Settings › Updates)".to_string()
            }
            Status::Idle => "Not checked yet (Help → Check for Updates…)".to_string(),
        }
    };
    text(t).font(type_::LABEL).color(muted())
}

// ── Settings › Updates ────────────────────────────────────────────────

/// "Checked today at 9:12 AM."
fn checked_line(secs: u64) -> Option<String> {
    if secs == 0 {
        return None;
    }
    let ms = secs as i64 * 1000;
    let now = update::now_secs() as i64 * 1000;
    let day = match crate::queue::day_label(ms, now).as_str() {
        "Today" => "today".to_string(),
        "Yesterday" => "yesterday".to_string(),
        d => format!("on {d}"),
    };
    Some(format!("Checked {day} at {}.", crate::queue::clock(ms)))
}

fn mb(bytes: u64) -> String {
    format!("{:.0} MB", bytes as f64 / 1_000_000.0)
}

fn capitalize(s: &str) -> String {
    let mut c = s.chars();
    match c.next() {
        Some(f) => f.to_uppercase().chain(c).collect(),
        None => String::new(),
    }
}

/// The status card's contents for the current state.
struct Card {
    dot: rune::Color,
    title: String,
    detail: Vec<String>,
    actions: Vec<El>,
    progress: Option<El>,
    skip: Option<String>,
}

fn card_state(s: &State, k: &Kit) -> Card {
    let p = &s.prefs.prefs;
    let checked = checked_line(p.update_checked_at);
    let mut c_ = Card {
        dot: muted(),
        title: String::new(),
        detail: Vec::new(),
        actions: Vec::new(),
        progress: None,
        skip: None,
    };
    let status = update::snapshot().status;
    if let Some(r) = s.update_ready() {
        let waits = s.update_waits();
        c_.dot = if waits { amber() } else { green() };
        c_.title = if waits {
            format!("OpenDTF {} will install after printing", r.release.shown())
        } else {
            format!("OpenDTF {} is downloaded and ready", r.release.shown())
        };
        let mut line = checked.clone().unwrap_or_default();
        if !line.is_empty() {
            line.push(' ');
        }
        line.push_str(
            "The download's signature was verified: it was built and signed by the OpenDTF \
             project.",
        );
        c_.detail.push(line);
        if waits {
            c_.detail.push(updater::WAIT_PRINTING.into());
        }
        c_.actions
            .push(whats_new_button(k, "prefs-update-whats-new", &r.release));
        c_.actions.push(restart_button(k, waits));
        c_.skip = Some(r.release.tag.clone());
        return c_;
    }
    match s.updater.stage() {
        Stage::Downloading {
            version,
            done,
            total,
        } => {
            c_.dot = accent();
            c_.title = format!("Downloading OpenDTF {version}…");
            let f = (total > 0).then(|| (done as f32 / total as f32).clamp(0.0, 1.0));
            c_.progress = Some(
                row()
                    .key("prefs-update-progress")
                    .w_full()
                    .gap(12.0)
                    .pl(20.0)
                    .center_y()
                    .child(Progress::new(f).build(k).grow(1.0))
                    .child(
                        text(if total > 0 {
                            format!("{} of {}", mb(done), mb(total))
                        } else {
                            mb(done)
                        })
                        .font(CAPTION)
                        .color(muted()),
                    ),
            );
            c_.detail
                .push("In the background: keep working, and printing.".into());
            return c_;
        }
        Stage::Verifying { version } => {
            c_.dot = accent();
            c_.title = format!("Checking the signature of OpenDTF {version}…");
            return c_;
        }
        Stage::Failed {
            version,
            why,
            unverified,
        } if !version.is_empty() => {
            c_.dot = amber();
            if unverified {
                c_.title = format!("OpenDTF {version} couldn't be verified");
                c_.detail.push(format!(
                    "Its signature or checksum didn't match the OpenDTF project's ({why}), so \
                     the download was deleted and nothing was installed. OpenDTF tries again \
                     later."
                ));
            } else {
                c_.title = format!("OpenDTF {version} couldn't be downloaded");
                c_.detail
                    .push(format!("{}. OpenDTF tries again later.", capitalize(&why)));
            }
            if let Status::Available(r) = &status {
                c_.actions.push(link_button(
                    k,
                    "Download",
                    "prefs-update-download",
                    download_url(r),
                    ButtonVariant::Neutral,
                ));
                c_.skip = Some(r.tag.clone());
            }
            return c_;
        }
        _ => {}
    }
    match &status {
        Status::Idle if update::running().is_none() => {
            c_.title = "Development build: no updates".into();
        }
        Status::Checking => c_.title = "Checking for updates…".into(),
        Status::Available(r) => {
            c_.dot = accent();
            c_.title = format!("OpenDTF {} is out", r.shown());
            c_.detail.extend(checked);
            if r.tag == p.update_skip {
                c_.detail.push("You skipped this version.".into());
            } else if let Some(why) = s.update_notice_reason(r) {
                c_.detail.push(why.into());
            } else {
                c_.detail.push("It downloads in the background.".into());
            }
            c_.actions
                .push(whats_new_button(k, "prefs-update-whats-new", r));
            c_.actions.push(link_button(
                k,
                "Download",
                "prefs-update-download",
                download_url(r),
                ButtonVariant::Neutral,
            ));
            if r.tag != p.update_skip {
                c_.skip = Some(r.tag.clone());
            }
        }
        Status::UpToDate => {
            c_.dot = green();
            c_.title = format!(
                "You're up to date: {} is the newest release",
                s.version_shown()
            );
            c_.detail.extend(checked);
        }
        Status::Failed(why) => {
            c_.dot = amber();
            c_.title = "Couldn't check for updates".into();
            c_.detail.push(format!("{}.", capitalize(why)));
        }
        Status::Idle if !p.check_updates => {
            c_.title = "Update checks are off".into();
            c_.detail.push("Check by hand with Check now.".into());
        }
        Status::Idle => {
            c_.title = "Not checked yet".into();
            c_.detail.extend(checked);
        }
    }
    c_
}

/// The status card: where the update stands, and what you can do.
fn status_card(s: &State, k: &Kit) -> El {
    let st = card_state(s, k);
    let head = row()
        .w_full()
        .gap(12.0)
        .center_y()
        .child(el().size(8.0, 8.0).radius(4.0).fill(st.dot))
        .child(
            text(st.title)
                .font(BODY)
                .color(txt())
                .grow(1.0)
                .shrink()
                .min_w(0.0)
                .wrap()
                .key("prefs-update-status"),
        )
        .children(st.actions);
    let mut main = col()
        .key("prefs-update-card")
        .w_full()
        .px(18.0)
        .py(14.0)
        .gap(8.0)
        .child(head)
        .children(st.progress);
    for d in st.detail {
        main = main.child(
            text(d)
                .font(CAPTION)
                .color(muted())
                .w_full()
                .wrap()
                .pl(20.0),
        );
    }
    let links = row()
        .w_full()
        .px(12.0)
        .py(8.0)
        .gap(4.0)
        .center_y()
        .child(
            Button::new("Check now")
                .variant(ButtonVariant::Ghost)
                .control_size(ControlSize::Small)
                .on_press(|_: &mut State| update::check())
                .build(k)
                .key("prefs-check-now"),
        )
        .children(st.skip.map(|tag| {
            Button::new("Skip this version")
                .variant(ButtonVariant::Ghost)
                .control_size(ControlSize::Small)
                .on_press(move |s: &mut State| s.skip_update(tag.clone()))
                .build(k)
                .key("prefs-update-skip")
        }))
        .child(el().grow(1.0))
        .child(small_link(
            k,
            "All release notes",
            "prefs-update-releases",
            RELEASES_PAGE.into(),
        ));
    card(None, vec![main, links])
}

/// Settings › App › Updates.
pub fn page(s: &State, k: &Kit) -> Vec<El> {
    let p = &s.prefs.prefs;
    let intro = row().w_full().px(4.0).child(
        text(format!(
            "You're on OpenDTF {}. OpenDTF checks GitHub for a newer release once a day.",
            s.version_shown()
        ))
        .font(BODY)
        .color(muted())
        .w_full()
        .wrap()
        .key("prefs-update-intro"),
    );
    let switches = card(
        None,
        vec![
            setting(
                "Install updates automatically",
                "Downloads new stable releases in the background and installs them when you \
                 restart or quit OpenDTF. Never while the printer is printing, cleaning or \
                 moving, or while the queue has jobs.",
                switch(
                    k,
                    "prefs-auto-install",
                    "Install updates automatically",
                    p.auto_install,
                    |s: &mut State| {
                        let on = !s.prefs.prefs.auto_install;
                        s.set_auto_install(on)
                    },
                ),
            ),
            setting(
                "Check for updates",
                "Off: OpenDTF never contacts GitHub. You can still check by hand below.",
                switch(
                    k,
                    "prefs-check-updates",
                    "Check for updates",
                    p.check_updates,
                    |s: &mut State| {
                        let on = !s.prefs.prefs.check_updates;
                        s.set_check_updates(on)
                    },
                ),
            ),
        ],
    );
    let foot = row().w_full().px(4.0).child(
        text(
            "Stable releases only. Test versions (alpha, beta, rc) are offered only if you \
             installed one yourself. On Linux, .deb and tarball installs show a notice instead: \
             update them with your package manager or the new download."
                .to_string(),
        )
        .font(CAPTION)
        .color(muted())
        .w_full()
        .wrap()
        .key("prefs-update-foot"),
    );
    vec![intro, switches, status_card(s, k), foot]
}

// ── What's new ────────────────────────────────────────────────────────

/// The release notes as plain text blocks.
fn notes_view(notes: &str) -> El {
    let blocks = updater::notes_blocks(notes);
    let mut out = col().w_full().gap(8.0);
    if blocks.is_empty() {
        return out.child(label("This release has no notes.").w_full().wrap());
    }
    for b in blocks {
        out = out.child(match b {
            Block::Heading(t) => text(t)
                .font(type_::LABEL)
                .color(txt())
                .w_full()
                .wrap()
                .pt(6.0),
            Block::Bullet(t) => row()
                .w_full()
                .gap(8.0)
                .child(text("•".to_string()).font(BODY).color(muted()))
                .child(
                    text(t)
                        .font(BODY)
                        .color(txt())
                        .grow(1.0)
                        .shrink()
                        .min_w(0.0)
                        .wrap(),
                ),
            Block::Para(t) => text(t).font(BODY).color(muted()).w_full().wrap(),
        });
    }
    out
}

/// "What's new in OpenDTF X", once after an update.
pub fn whats_new(s: &State, k: &Kit, layer: &mut Vec<El>) {
    let Some(w) = &s.whats_new else { return };
    // The release notes on the website (the GitHub page is for downloads).
    let url =
        crate::support::release_notes_url(&crate::support::release_tag(&w.html_url, &w.version));
    let body = col()
        .key("whats-new-scroll")
        .w_full()
        .h(340.0)
        .scroll(rune::ScrollSpec {
            stick_bottom: false,
        })
        .child(notes_view(&w.notes).key("whats-new-notes"));
    let ahead = w.ahead;
    let ready = ahead && s.update_ready().is_some();
    let footer = if ahead {
        // Before installing: the notes the update brought, then install.
        row()
            .w_full()
            .gap(6.0)
            .center_y()
            .children((!url.is_empty()).then(|| {
                small_link(
                    k,
                    "Release notes on opendtf.dev",
                    "whats-new-github",
                    url.clone(),
                )
            }))
            .child(el().grow(1.0))
            .child(
                Button::new(if ready { "Later" } else { "Close" })
                    .variant(if ready {
                        ButtonVariant::Ghost
                    } else {
                        ButtonVariant::Contrast
                    })
                    .on_press(|s: &mut State| s.whats_new = None)
                    .build(k)
                    .key("whats-new-ok"),
            )
            .children(ready.then(|| restart_button(k, s.update_waits())))
    } else {
        row()
            .w_full()
            .gap(6.0)
            .center_y()
            .children((!url.is_empty()).then(|| {
                small_link(
                    k,
                    "Full release notes on opendtf.dev",
                    "whats-new-github",
                    url,
                )
            }))
            .child(
                Button::new("Settings › Updates")
                    .variant(ButtonVariant::Ghost)
                    .control_size(ControlSize::Small)
                    .on_press(|s: &mut State| {
                        s.whats_new = None;
                        s.open_prefs();
                        s.prefs_open_page(crate::prefs::Page::Updates);
                    })
                    .build(k)
                    .key("whats-new-settings"),
            )
            .child(el().grow(1.0))
            .child(
                Button::new("Got it")
                    .variant(ButtonVariant::Contrast)
                    .on_press(|s: &mut State| s.whats_new = None)
                    .build(k)
                    .key("whats-new-ok"),
            )
    };
    let about = if !ahead {
        format!("Updated from {}", w.from)
    } else if ready {
        if s.update_waits() {
            format!("Ready to install after printing · you have {}", w.from)
        } else {
            format!("Ready to install · you have {}", w.from)
        }
    } else {
        format!("Available · you have {}", w.from)
    };
    Dialog::new("whats-new", format!("What's new in OpenDTF {}", w.version))
        .description(about)
        .width(560.0)
        .fit()
        .body_padded(true)
        .open(true)
        .on_close(|s: &mut State| s.whats_new = None)
        .child(body)
        .footer(footer)
        .build(k, layer);
}
