//! The update notice: the status bar's "Update available" chip and its
//! popover, the Help → Check for Updates… dialog body, and the line in
//! Help → About. See `update.rs`.

use rune::tok::type_;
use rune::{Cursor, El, Tx, col, el, row, text};
use rune_kit::{Button, ButtonVariant, Kit, Placement, Popover};

use crate::State;
use crate::update::{self, INSTALL_PS1, Release, Status};
use crate::view::{c, label, muted, txt};

/// The status bar's chip, when a newer release is waiting (and the printer
/// is idle).
pub fn status_chip(s: &State, k: &Kit, layer: &mut Vec<El>) -> Option<El> {
    let r = s.update_notice()?;
    let trigger = row()
        .key("update-chip")
        .role("button")
        .label(format!("Update available: OpenDTF {}", r.shown()))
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
        .child(el().size(7.0, 7.0).radius(3.5).fill(c(0x4c8dff)))
        .child(
            text(format!("Update available · {}", r.shown()))
                .font(type_::LABEL)
                .color(txt())
                .max_lines(1),
        )
        .on_press(|s: &mut State| s.update_open = !s.update_open);
    Some(
        Popover::new("update-menu")
            .trigger(trigger)
            .placement(Placement::TopStart)
            .width(340.0)
            .child(available(k, &r, true))
            .open(s.update_open)
            .on_close(|s: &mut State| s.update_open = false)
            .build(k, layer),
    )
}

/// What a newer release offers: what's new, how to get it, skip.
fn available(k: &Kit, r: &Release, skip: bool) -> El {
    let what = r.html_url.clone();
    let mut out = col()
        .w_full()
        .gap(10.0)
        .child(
            text(format!("OpenDTF {} is available", r.shown()))
                .font(type_::LABEL)
                .color(txt()),
        )
        .child(label(format!(
            "You have {}.",
            opendtf_protocol::version::display()
        )));
    if cfg!(windows) {
        out = out
            .child(label(
                "To update, paste this line in PowerShell. It keeps your settings.",
            ))
            .child(command(k));
    }
    let download = if cfg!(target_os = "macos") {
        Some((
            "Download",
            r.dmg_url.clone().unwrap_or_else(|| what.clone()),
        ))
    } else if cfg!(windows) {
        r.exe_url.clone().map(|u| ("Download installer", u))
    } else {
        None
    };
    let link = |title: &'static str, key: &'static str, url: String, primary: bool| {
        Button::new(title)
            .variant(if primary {
                ButtonVariant::Contrast
            } else {
                ButtonVariant::Ghost
            })
            .on_press(move |s: &mut State, tx: &mut Tx| {
                if tx.open_url(&url).is_err() {
                    s.message = Some(format!("Couldn't open {url}"));
                }
            })
            .build(k)
            .key(key)
    };
    let tag = r.tag.clone();
    let whats_new_primary = download.is_none() && !cfg!(windows);
    out.child(
        row()
            .w_full()
            .gap(6.0)
            .center_y()
            .children(download.map(|(t, u)| link(t, "update-download", u, true)))
            .child(link(
                "What's new",
                "update-whats-new",
                what,
                whats_new_primary,
            ))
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
pub fn check_body(k: &Kit) -> El {
    let line = |t: String| label(t).w_full().wrap();
    match update::snapshot().status {
        Status::Idle | Status::Checking => line("Checking GitHub for a newer version…".into()),
        Status::UpToDate => line(format!(
            "You're up to date: OpenDTF {} is the newest release.",
            opendtf_protocol::version::display()
        )),
        Status::Available(r) => available(k, &r, false),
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
    } else {
        match update::snapshot().status {
            Status::UpToDate => "You're up to date".to_string(),
            Status::Available(r) => format!("Update available: {}", r.shown()),
            Status::Failed(_) => "Couldn't check for updates".to_string(),
            Status::Checking => "Checking for updates…".to_string(),
            Status::Idle if !s.prefs.prefs.check_updates => {
                "Update checks are off (Settings → Updates)".to_string()
            }
            Status::Idle => "Not checked yet (Help → Check for Updates…)".to_string(),
        }
    };
    text(t).font(type_::LABEL).color(muted())
}
