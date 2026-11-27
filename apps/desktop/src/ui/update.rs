//! Updates run in the background. A release found by the startup check shows as a small
//! indicator in the shell ([`shell_indicator`]) and in Settings → About, never as a modal over
//! the page: the offer and the download sit in a non-blocking popover under the top bar
//! ([`prompt`] while the details are open), and progress keeps showing in the indicator and in
//! About. Only the one real decision, restarting into an installed build, opens a dialog.

use std::sync::atomic::Ordering;

use rune::{Color, El, Transition, Tx, col, el, row, text};
use vidcue_services::update::Release;

use crate::app::App;
use crate::icons as ic;
use crate::theme::{Theme, sz, ty};
use crate::ui::widgets::{self, Kind, badge, button};
use crate::updater::{self, Method, State, VERSION};
use rune::icon;

fn note(t: &Theme, ok: bool, msg: &str) -> El {
    let c = if ok { t.success } else { t.error };
    text(msg).font(ty::SMALL).color(c).wrap()
}

fn release_page(t: &Theme, release: &Release, kind: Kind, label: &str) -> El {
    let url = release.url.clone();
    button(t, label, Some(&ic::EXTERNAL), kind).on_press_tx(move |_: &mut App, tx: &mut Tx| {
        let _ = tx.open_url(&url);
    })
}

fn megabytes(bytes: u64) -> String {
    format!("{:.1} MB", bytes as f64 / 1_000_000.0)
}

/// What "Update now" will do on this copy, in one sentence.
fn how(method: &Method) -> &'static str {
    match method {
        Method::WindowsInstaller => {
            "Vidcue downloads the installer, closes, updates and opens again. Settings, history and downloads are kept."
        }
        Method::Source { .. } => {
            "Vidcue builds the release from source with install.sh, as when you installed it. This takes a few minutes and needs git and Rust."
        }
        Method::Manual => {
            if cfg!(windows) {
                "This is a portable copy: download Vidcue-portable.zip or the installer from the release page."
            } else {
                "This copy was not installed with install.sh, so Vidcue cannot replace it. Update it the way you installed it."
            }
        }
    }
}

/// The buttons for an available release.
fn offer_actions(app: &App, release: &Release) -> El {
    let t = &app.theme;
    let mut r = row().gap(10.0).center_y();
    if app.update.method == Method::Manual {
        r = r.child(release_page(t, release, Kind::Primary, "Open release page"));
    } else {
        r = r
            .child(
                button(t, "Update now", Some(&ic::DOWNLOAD), Kind::Primary)
                    .key("update-now")
                    .on_press(updater::install),
            )
            .child(release_page(t, release, Kind::Secondary, "Release notes"));
    }
    r
}

/// How far an installer download has got, 0–1, when its size is known.
fn download_fraction(app: &App, release: &Release) -> Option<f32> {
    if app.update.method != Method::WindowsInstaller {
        return None;
    }
    let total = release.windows_installer().map(|a| a.size).unwrap_or(0);
    (total > 0).then(|| {
        let got = app.update.progress.bytes.load(Ordering::Relaxed);
        (got as f64 / total as f64).clamp(0.0, 1.0) as f32
    })
}

fn progress_bar(t: &Theme, frac: f32, h: f32) -> El {
    el().w_full().h(h).radius(h / 2.0).fill(t.overlay).child(
        el().w_frac(frac.clamp(0.0, 1.0))
            .h(h)
            .radius(h / 2.0)
            .fill(t.accent)
            .motion(rune::tok::motion::GLIDE),
    )
}

/// The progress of an install under way.
fn installing(app: &App, release: &Release) -> El {
    let t = &app.theme;
    let mut c = col().w_full().gap(8.0);
    match app.update.method {
        Method::WindowsInstaller => {
            let got = app.update.progress.bytes.load(Ordering::Relaxed);
            let total = release.windows_installer().map(|a| a.size).unwrap_or(0);
            let label = if total > 0 && got >= total {
                "Starting the installer. Vidcue will close and open again.".to_owned()
            } else if total > 0 {
                format!(
                    "Downloading {} · {} of {}",
                    release.tag,
                    megabytes(got),
                    megabytes(total)
                )
            } else {
                format!("Downloading {}…", release.tag)
            };
            c = c
                .child(text(label).font(ty::SMALL).color(t.text))
                .child(progress_bar(
                    t,
                    download_fraction(app, release).unwrap_or(0.0),
                    4.0,
                ))
                .child(
                    text("You can keep using Vidcue while it downloads.")
                        .font(ty::SMALL)
                        .color(t.muted),
                );
        }
        _ => {
            let line = app.update.progress.line.lock().unwrap().clone();
            c = c
                .child(
                    text(format!(
                        "Building {} from source. This can take a few minutes; you can keep using Vidcue.",
                        release.tag
                    ))
                    .font(ty::SMALL)
                    .color(t.text)
                    .wrap(),
                )
                .child(
                    text(if line.is_empty() { "Starting…".into() } else { line })
                        .font(ty::NUM)
                        .color(t.muted)
                        .truncate(),
                );
        }
    }
    c
}

/// Settings → About's status block under "Check now".
pub fn status(app: &App) -> El {
    let t = &app.theme;
    match &app.update.state {
        State::Idle => text("").font(ty::SMALL),
        State::Checking => text("Checking for updates…").font(ty::SMALL).color(t.muted),
        State::UpToDate => note(
            t,
            true,
            &format!("You are on the latest version ({VERSION})."),
        ),
        State::Failed(e) => note(t, false, e),
        State::Available(release) => {
            let mut c = col()
                .w_full()
                .gap(8.0)
                .transition(Transition::opacity())
                .child(
                    row()
                        .gap(10.0)
                        .center_y()
                        .child(badge("New", t.accent, t.on_accent))
                        .child(
                            text(format!("{} is available", release.tag))
                                .font(ty::BODY_STRONG)
                                .color(t.text),
                        ),
                );
            for n in &release.notes {
                c = c.child(text(n).font(ty::SMALL).color(t.muted).wrap());
            }
            c.child(
                text(how(&app.update.method))
                    .font(ty::SMALL)
                    .color(t.muted)
                    .wrap(),
            )
            .child(offer_actions(app, release))
        }
        State::Installing(release) => installing(app, release),
        State::Installed(release) => installed(app, release),
    }
}

fn installed(app: &App, release: &Release) -> El {
    let t = &app.theme;
    col()
        .w_full()
        .gap(10.0)
        .child(note(
            t,
            true,
            &format!(
                "{} is installed. It starts when you restart Vidcue.",
                release.tag
            ),
        ))
        .child(
            row().child(
                button(t, "Restart now", Some(&ic::REFRESH), Kind::Primary)
                    .key("update-restart")
                    .on_press_tx(|s: &mut App, tx: &mut Tx| updater::restart(s, tx)),
            ),
        )
}

/// The shell's update indicator: nothing until a release is found, then a small pill. It
/// reads "Update" with an accent dot while a release waits, "Updating 38 %" with a thin bar
/// while it downloads or builds, and "Restart to update" once the new build is in place.
/// Pressing it opens the details popover (or the restart dialog). Mount it once in the
/// shell's chrome; it takes no room when there is nothing to say.
pub fn shell_indicator(app: &App) -> El {
    let t = &app.theme;
    let Some(release) = app.update.release() else {
        return el().key("update-indicator-none");
    };
    let pill = |label: String, primary: bool| {
        row()
            .key("update-indicator")
            .h(32.0)
            .px(12.0)
            .gap(8.0)
            .center_y()
            .radius(sz::R_PILL)
            .fill(if primary { t.accent } else { t.surface })
            .border(1.0, if primary { t.accent } else { t.hairline })
            .hover(if primary {
                t.accent.mix(Color::WHITE, 0.12)
            } else {
                t.hover
            })
            .press_scale(0.96)
            .role("button")
            .label(label.as_str())
            .focusable(true)
            .cursor(rune::Cursor::Pointer)
            .transition(Transition::opacity())
            .on_press(|s: &mut App| s.update.prompt = !s.update.prompt)
    };
    match &app.update.state {
        State::Available(_) => pill("Update".into(), false)
            .child(el().size(8.0, 8.0).radius(4.0).fill(t.accent))
            .child(text("Update").font(ty::SMALL_STRONG).color(t.text)),
        State::Installing(_) => {
            let frac = download_fraction(app, release);
            let label = match frac {
                Some(f) => format!("Updating {:.0} %", f * 100.0),
                None => "Updating…".to_owned(),
            };
            pill(label.clone(), false)
                .child(icon(&ic::DOWNLOAD, 14.0).color(t.accent))
                .child(
                    col()
                        .gap(4.0)
                        .child(text(label).font(ty::SMALL_STRONG).color(t.text))
                        .child(
                            el().w(84.0)
                                .child(progress_bar(t, frac.unwrap_or(0.35), 3.0)),
                        ),
                )
        }
        State::Installed(_) => pill("Restart to update".into(), true)
            .child(icon(&ic::REFRESH, 14.0).color(t.on_accent))
            .child(
                text("Restart to update")
                    .font(ty::SMALL_STRONG)
                    .color(t.on_accent),
            ),
        _ => el().key("update-indicator-none"),
    }
}

/// The update's details while they are open: a popover under the top bar for the offer and
/// the download (the page stays usable and undimmed beside it), and a dialog only when the
/// new build is installed and Vidcue has to restart into it.
pub fn prompt(app: &App) -> El {
    let t = &app.theme;
    let Some(release) = app.update.release() else {
        return el().key("update-prompt-none");
    };
    if matches!(app.update.state, State::Installed(_)) {
        return restart_dialog(app, release);
    }
    let close = |label: &str, key: &str| {
        button(t, label, None, Kind::Secondary)
            .key(key)
            .on_press(|s: &mut App| s.update.prompt = false)
    };
    let mut body = col().w_full().gap(10.0).child(
        row()
            .w_full()
            .gap(10.0)
            .center_y()
            .child(badge("New", t.accent, t.on_accent))
            .child(
                text(format!("Vidcue {}", release.version))
                    .font(ty::H3)
                    .color(t.text)
                    .grow(1.0),
            )
            .child(
                widgets::icon_button(t, &ic::CLOSE, "Close", 30.0)
                    .key("update-close")
                    .on_press(|s: &mut App| s.update.prompt = false),
            ),
    );
    let mut footer = row().w_full().gap(8.0).center_y();
    match &app.update.state {
        State::Available(_) => {
            body = body.child(
                text(format!("You have {VERSION}."))
                    .font(ty::SMALL)
                    .color(t.muted),
            );
            for n in release.notes.iter().take(3) {
                body = body.child(
                    row()
                        .gap(8.0)
                        .items_start()
                        .child(el().mt(7.0).size(4.0, 4.0).radius(2.0).fill(t.muted))
                        .child(text(n).font(ty::SMALL).color(t.text).wrap().grow(1.0)),
                );
            }
            body = body.child(
                text(how(&app.update.method))
                    .font(ty::SMALL)
                    .color(t.muted)
                    .wrap(),
            );
            // The main choice on one line, the quieter ones under it, so nothing is cut off.
            footer = footer.child(offer_actions(app, release));
            body = body.child(footer);
            footer = row()
                .w_full()
                .gap(8.0)
                .center_y()
                .child(
                    button(t, "Skip this version", None, Kind::Ghost)
                        .key("update-skip")
                        .on_press(updater::skip),
                )
                .child(widgets::spacer_el())
                .child(close("Later", "update-later"));
        }
        State::Installing(_) => {
            body = body.child(installing(app, release));
            footer = footer
                .child(widgets::spacer_el())
                .child(close("Hide", "update-hide"));
        }
        _ => {}
    }
    let r = 18.0;
    let card = col()
        .key("update-card")
        .w(380.0)
        .radius(r)
        .clip_rounded(r)
        .padding(20.0)
        .gap(16.0)
        .fill(t.surface.alpha(0.97))
        .backdrop_blur(30.0)
        .border(1.0, t.border)
        .shadow(16.0, 48.0, t.shadow)
        .transition(Transition::scale(0.97).combined(Transition::opacity()))
        .role("dialog")
        .label("Update")
        .child(body)
        .child(footer);
    // No scrim and no modal: the page beside the popover stays as it was.
    el().key("update-popover")
        .pin(None, Some(sz::TOPBAR), Some(sz::PAGE_PAD - 8.0), None)
        .child(card)
}

/// "Restart to update": the one update step that needs a decision, so it is a dialog.
fn restart_dialog(app: &App, release: &Release) -> El {
    let t = &app.theme;
    let r = 24.0;
    let card = col()
        .key("update-card")
        .w(480.0)
        .radius(r)
        .clip_rounded(r)
        .padding(28.0)
        .gap(20.0)
        .fill(t.surface.alpha(0.96))
        .backdrop_blur(30.0)
        .border(1.0, t.border)
        .shadow(24.0, 80.0, t.shadow)
        .transition(Transition::scale(0.95).combined(Transition::opacity()))
        .role("dialog")
        .label("Restart to update")
        .child(
            col()
                .gap(10.0)
                .child(text("Restart to update").font(ty::H3).color(t.text))
                .child(
                    text(format!(
                        "Vidcue {} is installed. Restart now to start using it; what is playing stops. \
                         Otherwise it starts the next time you open Vidcue.",
                        release.version
                    ))
                    .font(ty::BODY)
                    .color(t.muted)
                    .wrap(),
                ),
        )
        .child(
            row()
                .w_full()
                .gap(10.0)
                .center_y()
                .child(widgets::spacer_el())
                .child(
                    button(t, "Later", None, Kind::Secondary)
                        .key("update-later")
                        .on_press(|s: &mut App| s.update.prompt = false),
                )
                .child(
                    button(t, "Restart now", Some(&ic::REFRESH), Kind::Primary)
                        .key("update-restart")
                        .on_press_tx(|s: &mut App, tx: &mut Tx| updater::restart(s, tx)),
                ),
        );
    el().key("update-prompt")
        .pin(Some(0.0), Some(0.0), Some(0.0), Some(0.0))
        .center()
        .fill(t.scrim)
        .transition(Transition::opacity())
        .child(card)
        .modal(false, |s: &mut App| s.update.prompt = false)
}
