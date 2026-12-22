//! Downloads: the shared download worker (`vidcue_services::download`, native extractor or
//! yt-dlp per the download backend setting) behind a desktop queue with transfers, the
//! downloaded library and offline playlists. Finished files play locally when
//! "prefer offline" is on. The queue survives restarts; interrupted jobs resume.

use std::collections::HashMap;
use std::path::Path;

use rune::{Cx, El, ScrollSpec, Transition, Tx, col, el, row, text};
use serde_json::json;
use tokio_util::sync::CancellationToken;
use uuid::Uuid;
use vidcue_core::{DownloadQueue, Job, JobEvent, JobState, Media, MediaKind};

use crate::app::{App, FeedRoute, ToastAction, ToastKind};
use crate::backend::{Backend, op};
use crate::icons as ic;
use crate::theme::{sz, ty};
use crate::ui::widgets;

pub struct Downloads {
    pub queue: DownloadQueue,
    cancels: HashMap<Uuid, CancellationToken>,
    dirty: bool,
    loaded: bool,
}

impl Downloads {
    pub fn new(be: &Backend) -> Self {
        let mut queue: DownloadQueue = std::fs::read(be.paths.file("downloads.json"))
            .ok()
            .and_then(|b| serde_json::from_slice(&b).ok())
            .unwrap_or_default();
        for j in &mut queue.jobs {
            j.restart_recovery();
        }
        Self {
            queue,
            cancels: HashMap::new(),
            dirty: false,
            loaded: false,
        }
    }

    pub fn active_count(&self) -> usize {
        self.queue
            .jobs
            .iter()
            .filter(|j| j.state.active() || j.state == JobState::Queued)
            .count()
    }

    pub fn overall_fraction(&self) -> f64 {
        let active: Vec<&Job> = self
            .queue
            .jobs
            .iter()
            .filter(|j| j.state.active() || j.state == JobState::Queued)
            .collect();
        if active.is_empty() {
            return 0.0;
        }
        active
            .iter()
            .map(|j| j.progress.fraction().unwrap_or(0.0))
            .sum::<f64>()
            / active.len() as f64
    }

    fn save(&mut self, be: &Backend) {
        self.dirty = false;
        if be.offline {
            return;
        }
        if let Ok(bytes) = serde_json::to_vec(&self.queue) {
            let _ = vidcue_providers::paths::atomic_write(&be.paths.file("downloads.json"), &bytes);
        }
    }
}

pub fn enter(app: &mut App) {
    crate::ui::library::refresh_playlists(app);
}

/// Resumes interrupted jobs after settings load.
pub fn resume(app: &mut App) {
    app.downloads.loaded = true;
}

/// A finished file for `media`, when prefer-offline is on.
pub fn local_file(app: &App, media: &Media, audio: bool) -> Option<String> {
    if !app.config.prefer_offline {
        return None;
    }
    app.downloads
        .queue
        .jobs
        .iter()
        .filter(|j| {
            j.state == JobState::Done
                && j.media.url == media.url
                && (j.options.audio == audio || !audio)
        })
        .flat_map(|j| j.outputs.iter())
        .find(|p| p.is_file())
        .map(|p| p.to_string_lossy().into_owned())
}

fn options(app: &App, audio: bool) -> vidcue_core::DownloadOptions {
    let mut config = app.config.clone();
    app.be.paths.shared.fill_directories(&mut config);
    let mut o = config.download.clone();
    o.audio = audio;
    o
}

pub fn add(app: &mut App, media: &Media, audio: bool) {
    if app.queue_contains(media, audio) {
        app.toast(ToastKind::Info, "That's already in Downloads");
        return;
    }
    let job = Job::new(media.clone(), options(app, audio));
    app.downloads.queue.jobs.push(job);
    app.downloads.dirty = true;
    app.toast_with(
        ToastKind::Success,
        format!("Downloading “{}”", media.title),
        Some(("View".into(), ToastAction::OpenDownloads)),
    );
}

impl App {
    fn queue_contains(&self, media: &Media, audio: bool) -> bool {
        self.downloads.queue.jobs.iter().any(|j| {
            j.media.url == media.url
                && j.options.audio == audio
                && !matches!(j.state, JobState::Error | JobState::Cancelled)
        })
    }
}

/// Downloads a whole playlist or album as one grouped job (yt-dlp/native playlist mode).
pub fn add_collection(app: &mut App, route: &FeedRoute) {
    let state = app.feeds.get(route);
    let title = state
        .map(|s| s.title.clone())
        .filter(|t| !t.is_empty())
        .unwrap_or_else(|| route.title.clone());
    let items: Vec<Media> = state
        .map(|s| {
            s.items
                .iter()
                .filter(|m| !m.collection())
                .cloned()
                .collect()
        })
        .unwrap_or_default();
    if items.is_empty() {
        app.toast(ToastKind::Info, "Nothing to download yet");
        return;
    }
    let audio = route.tab == crate::app::Tab::Music;
    let group = Uuid::new_v4().to_string();
    let n = items.len();
    for (i, m) in items.into_iter().enumerate() {
        if app.queue_contains(&m, audio) {
            continue;
        }
        let mut job = Job::new(m, options(app, audio));
        job.group_id = Some(group.clone());
        job.group_title = Some(title.clone());
        job.entry_index = Some(i);
        app.downloads.queue.jobs.push(job);
    }
    app.downloads.dirty = true;
    app.toast_with(
        ToastKind::Success,
        format!("Downloading {n} items from “{title}”"),
        Some(("View".into(), ToastAction::OpenDownloads)),
    );
}

pub fn enqueue_collection(app: &mut App, route: &FeedRoute) {
    app.be.call(
        op(
            "enqueue_collection",
            json!({ "request": route.request, "music": route.tab.music() }),
        ),
        |app, r, _| match r {
            Ok(v) => {
                app.toast(
                    ToastKind::Success,
                    format!("Added {} to the queue", v["added"].as_u64().unwrap_or(0)),
                );
                app.player.refresh_up_next(&app.be);
            }
            Err(e) => app.toast(ToastKind::Error, e.message),
        },
    );
}

fn start(app: &mut App, id: Uuid) {
    let Some(job) = app.downloads.queue.jobs.iter_mut().find(|j| j.id == id) else {
        return;
    };
    job.invalidate(JobState::Resolving);
    job.error = None;
    let job = job.clone();
    let cancel = CancellationToken::new();
    app.downloads.cancels.insert(id, cancel.clone());
    let mut config = app.config.clone();
    app.be.paths.shared.fill_directories(&mut config);
    let paths = app.be.paths.shared.clone();
    let be = app.be.clone();
    let (tx, mut rx) = tokio::sync::mpsc::channel::<JobEvent>(64);
    app.be.rt.spawn(vidcue_services::download::execute(
        job, config, paths, None, cancel, tx,
    ));
    app.be.rt.spawn(async move {
        while let Some(ev) = rx.recv().await {
            be.land(Box::new(move |app, _| {
                let finished = matches!(
                    ev.update,
                    vidcue_core::JobUpdate::Finished | vidcue_core::JobUpdate::Failed { .. }
                );
                let id = ev.id;
                if app.downloads.queue.apply(ev) {
                    app.downloads.dirty |= finished;
                }
                if finished {
                    app.downloads.cancels.remove(&id);
                    if let Some(j) = app.downloads.queue.jobs.iter().find(|j| j.id == id) {
                        match j.state {
                            JobState::Done => {
                                let t = j.media.title.clone();
                                app.toast(ToastKind::Success, format!("Downloaded “{t}”"));
                            }
                            JobState::Error => {
                                let t = j.media.title.clone();
                                app.toast(ToastKind::Error, format!("“{t}” failed to download"));
                            }
                            _ => {}
                        }
                    }
                }
            }));
        }
    });
}

/// Starts queued jobs up to the concurrency setting; saves the queue when it changed.
pub fn tick(app: &mut App) -> bool {
    if !app.downloads.loaded || app.offline() {
        return false;
    }
    let limit = app.config.concurrency.clamp(1, 16);
    let now = vidcue_core::schedule::unix_now();
    let running = app
        .downloads
        .queue
        .jobs
        .iter()
        .filter(|j| j.state.active())
        .count();
    let ready: Vec<Uuid> = app
        .downloads
        .queue
        .jobs
        .iter()
        .filter(|j| j.ready(now))
        .map(|j| j.id)
        .take(limit.saturating_sub(running))
        .collect();
    let started = !ready.is_empty();
    for id in ready {
        start(app, id);
    }
    if app.downloads.dirty || started {
        let be = app.be.clone();
        app.downloads.save(&be);
    }
    started
}

pub fn pause(app: &mut App, id: Uuid) {
    if let Some(c) = app.downloads.cancels.remove(&id) {
        c.cancel();
    }
    if let Some(j) = app.downloads.queue.jobs.iter_mut().find(|j| j.id == id) {
        j.invalidate(JobState::Paused);
    }
    app.downloads.dirty = true;
}

pub fn resume_job(app: &mut App, id: Uuid) {
    if let Some(j) = app.downloads.queue.jobs.iter_mut().find(|j| j.id == id) {
        j.invalidate(JobState::Queued);
        j.not_before = None;
        j.error = None;
    }
    app.downloads.dirty = true;
}

pub fn remove(app: &mut App, id: Uuid, delete_files: bool) {
    pause(app, id);
    if delete_files && let Some(j) = app.downloads.queue.jobs.iter().find(|j| j.id == id) {
        for p in &j.outputs {
            let _ = std::fs::remove_file(p);
        }
    }
    app.downloads.queue.remove(id);
    app.downloads.dirty = true;
}

fn state_label(j: &Job) -> String {
    match j.state {
        JobState::Queued => "Waiting".into(),
        JobState::Resolving => "Preparing".into(),
        JobState::Downloading => {
            let mut s = String::new();
            if let Some(f) = j.progress.fraction() {
                s.push_str(&format!("{:.0}%", f * 100.0));
            }
            if let Some(sp) = j.progress.speed {
                s.push_str(&format!(" · {}/s", bytes(sp as u64)));
            }
            if let Some(eta) = j.progress.eta {
                s.push_str(&format!(" · {} left", crate::player::mpv::clock(eta)));
            }
            if s.is_empty() {
                "Downloading".into()
            } else {
                s
            }
        }
        JobState::Merging => "Merging audio and video".into(),
        JobState::Converting => "Converting".into(),
        JobState::Backoff => format!("Retrying (attempt {})", j.attempt + 1),
        JobState::Paused => "Paused".into(),
        JobState::Cancelled => "Cancelled".into(),
        JobState::Done => "Downloaded".into(),
        JobState::Error => "Failed".into(),
    }
}

/// Why a row needs attention, in plain words, for the line under its title: the failure's
/// reason, or what happened to a finished file. `None` for rows that are fine.
fn attention_reason(j: &Job) -> Option<&'static str> {
    if missing(j) {
        Some("The file was moved or deleted. Redownload it, or locate it")
    } else if j.state == JobState::Error {
        Some(friendly_error(j.error.as_deref()))
    } else {
        None
    }
}

/// Plain-language copy for a failed download; the raw error stays available as a tooltip.
fn friendly_error(raw: Option<&str>) -> &'static str {
    let Some(raw) = raw else {
        return "Couldn’t download. Try again";
    };
    let l = raw.to_ascii_lowercase();
    if l.contains("403") || l.contains("expired") {
        "Link expired. Retry to fetch a fresh one"
    } else if l.contains("404") || l.contains("unavailable") || l.contains("private") {
        "This item is no longer available"
    } else if l.contains("space") || l.contains("enospc") {
        "Not enough disk space"
    } else if l.contains("permission") || l.contains("denied") {
        "Can’t write to the download folder"
    } else if l.contains("timed out")
        || l.contains("timeout")
        || l.contains("connect")
        || l.contains("network")
        || l.contains("dns")
    {
        "Connection problem. Retry when you’re online"
    } else if l.contains("sign in") || l.contains("login") || l.contains("age") {
        "Needs a signed-in account"
    } else {
        "Couldn’t download. Try again"
    }
}

pub fn bytes(n: u64) -> String {
    let n = n as f64;
    if n >= 1e9 {
        format!("{:.1} GB", n / 1e9)
    } else if n >= 1e6 {
        format!("{:.1} MB", n / 1e6)
    } else {
        format!("{:.0} kB", n / 1e3)
    }
}

pub fn view(app: &App, _cx: &mut Cx<App>) -> El {
    let t = &app.theme;
    let dir = {
        let mut c = app.config.clone();
        app.be.paths.shared.fill_directories(&mut c);
        c.download.directory.clone()
    };
    let open_dir = dir.clone();
    let jobs = &app.downloads.queue.jobs;
    let shown = |j: &&Job| app.page_match([j.media.title.as_str(), j.media.creator.as_str()]);
    let attention: Vec<&Job> = jobs
        .iter()
        .filter(|j| needs_attention(j))
        .filter(shown)
        .collect();
    let active: Vec<&Job> = jobs
        .iter()
        .filter(|j| j.state != JobState::Done && !needs_attention(j))
        .filter(shown)
        .collect();
    let done: Vec<&Job> = jobs
        .iter()
        .filter(|j| j.state == JobState::Done && !missing(j))
        .filter(shown)
        .rev()
        .collect();
    // The Library header: title and count; Pause all / Resume all, the filter, and "…" (Clear
    // finished, Open folder) on the right.
    let filterable = !jobs.is_empty() || !app.page_filter.is_empty();
    let n = jobs.len();
    let mut more = Vec::new();
    if jobs.iter().any(|j| j.state == JobState::Done) {
        more.push(crate::ui::library::MoreItem {
            key: "clear-finished",
            glyph: &ic::CHECK,
            label: "Clear finished".into(),
            danger: false,
            run: std::rc::Rc::new(|s: &mut App, _: &mut Tx| clear_finished(s)),
        });
    }
    more.push(crate::ui::library::MoreItem {
        key: "open-folder",
        glyph: &ic::FOLDER,
        label: "Open downloads folder".into(),
        danger: false,
        run: std::rc::Rc::new(move |_: &mut App, tx: &mut Tx| open_folder(tx, &open_dir)),
    });
    let head = crate::ui::library::page_header(
        app,
        "Downloads",
        (n > 0).then(|| {
            if n == 1 {
                "1 item".into()
            } else {
                format!("{n} items")
            }
        }),
        None,
        bulk_button(app),
        filterable.then(|| crate::ui::library::page_filter_field(app, "Filter downloads")),
        more,
    );
    let mut body = col().w_full().gap(28.0);
    let none = attention.is_empty() && active.is_empty() && done.is_empty();
    if none && !app.page_filter.is_empty() {
        body = body.child(widgets::empty_state(
            t,
            &ic::SEARCH,
            "No matches",
            "No download matches that filter.",
        ));
    } else if none {
        body = body.child(widgets::empty_state(
            t,
            &ic::DOWNLOAD,
            "No downloads yet",
            "Download a video or song from its ⋮ menu, or a whole playlist from its page.",
        ));
    } else {
        if !attention.is_empty() {
            body = body.child(table(app, "Needs attention", "dl-attention", &attention));
        }
        if !active.is_empty() {
            body = body.child(table(app, "In progress", "dl-active", &active));
        }
        if !done.is_empty() {
            body = body.child(table(app, "Completed", "dl-done", &done));
        }
    }
    // One column for the header and the table, so the actions end where the rows end.
    let column = crate::ui::library::column_box(crate::ui::library::LIST_MAX);
    let page = col()
        .key("downloads")
        .w_full()
        .h_full()
        .scroll(ScrollSpec {
            stick_bottom: false,
        })
        .on_scroll_offset(crate::ui::topbar::track(app))
        .child(
            col()
                .w_full()
                .max_w(column)
                .px(sz::PAGE_PAD)
                .pt(sz::TOPBAR + 24.0)
                .pb(crate::ui::widgets::dock_inset(app))
                .gap(16.0)
                .child(head)
                .child(body),
        );
    el().w_full().h_full().child(page)
}

/// Pause all while anything runs or waits; Resume all once everything left is paused, failed
/// or cancelled. Nothing when there's nothing to start or stop.
fn bulk_button(app: &App) -> Option<El> {
    let t = &app.theme;
    let jobs = &app.downloads.queue.jobs;
    let running = jobs
        .iter()
        .any(|j| j.state.active() || j.state == JobState::Queued);
    let stopped = jobs.iter().any(|j| {
        matches!(
            j.state,
            JobState::Paused | JobState::Error | JobState::Cancelled
        )
    });
    if running {
        Some(
            widgets::button(
                t,
                "Pause all",
                Some(&ic::PAUSE_OUTLINE),
                widgets::Kind::Secondary,
            )
            .key("dl-pause-all")
            .on_press(pause_all),
        )
    } else if stopped {
        Some(
            widgets::button(t, "Resume all", Some(&ic::PLAY), widgets::Kind::Secondary)
                .key("dl-resume-all")
                .on_press(resume_all),
        )
    } else {
        None
    }
}

fn pause_all(app: &mut App) {
    let ids: Vec<Uuid> = app
        .downloads
        .queue
        .jobs
        .iter()
        .filter(|j| j.state.active() || j.state == JobState::Queued)
        .map(|j| j.id)
        .collect();
    for id in ids {
        pause(app, id);
    }
}

fn resume_all(app: &mut App) {
    let ids: Vec<Uuid> = app
        .downloads
        .queue
        .jobs
        .iter()
        .filter(|j| {
            matches!(
                j.state,
                JobState::Paused | JobState::Error | JobState::Cancelled
            )
        })
        .map(|j| j.id)
        .collect();
    for id in ids {
        resume_job(app, id);
    }
}

/// Takes finished items off the list; their files stay where they are.
fn clear_finished(app: &mut App) {
    let before = app.downloads.queue.jobs.len();
    app.downloads
        .queue
        .jobs
        .retain(|j| j.state != JobState::Done);
    let n = before - app.downloads.queue.jobs.len();
    app.downloads.dirty = true;
    if n > 0 {
        app.toast(
            ToastKind::Info,
            format!(
                "Cleared {n} finished {} (files are kept)",
                if n == 1 { "download" } else { "downloads" }
            ),
        );
    }
}

/// Column widths of the downloads table, on the Library's table width.
const STATUS_W: f32 = 170.0;
const SIZE_W: f32 = 84.0;
const ACT_W: f32 = 36.0;
const DL_ROW_H: f32 = 68.0;

/// A section of the table: its heading and count, the column labels, then the rows.
fn table(app: &App, title: &str, key: &str, jobs: &[&Job]) -> El {
    let t = &app.theme;
    let label = |s: &str| text(s).font(ty::LABEL).color(t.muted).max_lines(1);
    let header = row()
        .key(format!("{key}-cols"))
        .w_full()
        .h(30.0)
        .px(10.0)
        .gap(14.0)
        .center_y()
        .child(el().w(52.0))
        .child(el().grow(1.0).shrink().child(label("Title")))
        .child(el().w(STATUS_W).child(label("Status")))
        .child(el().w(SIZE_W).items_end().child(label("Size")))
        .child(el().w(ACT_W * 2.0 + 4.0));
    let mut c = col()
        .key(key.to_owned())
        .w_full()
        .child(
            row()
                .gap(10.0)
                .center_y()
                .pb(6.0)
                .child(text(title).font(ty::H2).color(t.text))
                .child(text(jobs.len().to_string()).font(ty::SMALL).color(t.muted)),
        )
        .child(el().w_full().mx(-10.0).child(header))
        // The rule under the labels spans exactly what the rows' separators span.
        .child(
            el().w_full()
                .pr(20.0)
                .child(el().w_full().h(1.0).fill(t.hairline)),
        );
    for j in jobs {
        c = c.child(el().w_full().mx(-10.0).child(job_row(app, j)));
    }
    c
}

/// The file a finished job wrote, when it's still there.
fn file_of(j: &Job) -> Option<std::path::PathBuf> {
    j.outputs.iter().find(|p| p.is_file()).cloned()
}

/// A finished job with no file on disk to play: it was moved or deleted, or (older entries)
/// never recorded where it went. It gets "File missing" with Redownload and Locate….
fn missing(j: &Job) -> bool {
    j.state == JobState::Done && file_of(j).is_none()
}

/// Jobs that stopped and wait for the user: failed, paused or cancelled. They get their own
/// section so "In progress" only holds what is actually moving or about to.
fn needs_attention(j: &Job) -> bool {
    matches!(
        j.state,
        JobState::Error | JobState::Paused | JobState::Cancelled
    ) || missing(j)
}

/// Starts a finished-but-missing job over: same item and options, fresh progress.
fn redownload(app: &mut App, id: Uuid) {
    if let Some(j) = app.downloads.queue.jobs.iter_mut().find(|j| j.id == id) {
        j.outputs.clear();
        j.progress = Default::default();
        j.completed_at = None;
        j.invalidate(JobState::Queued);
        j.not_before = None;
        j.error = None;
    }
    app.downloads.dirty = true;
}

/// Points a missing job at a file the user picks (they moved it), so it plays again.
fn locate(tx: &mut Tx, id: Uuid, audio: bool) {
    let exts: &[&str] = if audio {
        &["m4a", "mp3", "opus", "ogg", "flac", "webm", "aac", "wav"]
    } else {
        &["mp4", "mkv", "webm", "mov", "avi", "m4v"]
    };
    let options = rune::FileDialogOptions {
        title: "Locate the downloaded file".into(),
        ..Default::default()
    }
    .filter(if audio { "Audio files" } else { "Video files" }, exts)
    .filter("All files", &["*"]);
    tx.open_file(options, move |s: &mut App, r, _tx| match r {
        Ok(Some(path)) => {
            if let Some(j) = s.downloads.queue.jobs.iter_mut().find(|j| j.id == id) {
                j.outputs = vec![path];
            }
            s.downloads.dirty = true;
            s.toast(ToastKind::Success, "Found it. The download plays again");
        }
        Ok(None) => {}
        Err(e) => s.toast(ToastKind::Error, format!("File dialog unavailable: {e}")),
    });
}

/// One row: art, title with creator and kind, the status (a real bar only while bytes move;
/// a sweeping one while waiting, preparing or merging), the size, the main action and "…".
fn job_row(app: &App, j: &Job) -> El {
    let t = &app.theme;
    let id = j.id;
    let audio = j.options.audio;
    let mut media = j.media.clone();
    if audio {
        media.kind = MediaKind::Song;
    }
    let done = j.state == JobState::Done;
    let failed = j.state == JobState::Error || missing(j);
    let file = file_of(j);
    // Title, then creator · Audio/Video (and the playlist it came with).
    let mut sub = format!(
        "{} · {}",
        j.media.creator,
        if audio { "Audio" } else { "Video" }
    );
    if let Some(g) = &j.group_title {
        sub.push_str(&format!(" · {g}"));
    }
    let mut title = col()
        .grow(1.0)
        .shrink()
        .gap(2.0)
        .child(
            text(&j.media.title)
                .font(ty::BODY_STRONG)
                .color(t.text)
                .max_lines(1),
        )
        .child(text(sub).font(ty::SMALL).color(t.muted).max_lines(1));
    // The reason a row needs attention reads in full under its title, in the warning colour;
    // the status column keeps a short word (Failed, File missing) beside the action.
    let reason = attention_reason(j);
    if let Some(why) = reason {
        let mut line = text(why).font(ty::SMALL).color(t.warning).wrap().max_lines(2);
        if let Some(raw) = j.error.as_deref() {
            line = line.help(raw);
        }
        title = title.child(line);
    }
    let status = status_cell(app, j);
    let size = if let Some(p) = &file {
        std::fs::metadata(p)
            .map(|m| bytes(m.len()))
            .unwrap_or_default()
    } else if let Some(total) = j.progress.total.filter(|_| !done) {
        bytes(total)
    } else {
        // Size is bytes only; with no file and no reported total there's nothing honest to say.
        "—".into()
    };
    // The one action a row needs most, always in view: play what finished, pause what runs,
    // retry or resume what stopped.
    let lost = missing(j);
    let main: El = if lost {
        widgets::icon_button(t, &ic::DOWNLOAD, "Redownload", ACT_W)
            .key(format!("dl-redownload-{id}"))
            .on_press(move |s: &mut App| redownload(s, id))
    } else if done {
        let path = file.clone();
        let m = media.clone();
        widgets::icon_button(t, &ic::PLAY, "Play", ACT_W)
            .key(format!("dl-play-{id}"))
            .on_press(move |s: &mut App| {
                if let Some(p) = &path {
                    let mut m = m.clone();
                    m.url = p.to_string_lossy().into_owned();
                    play_local(s, m, audio);
                }
            })
    } else {
        match j.state {
            JobState::Paused | JobState::Error | JobState::Cancelled => widgets::icon_button(
                t,
                if failed { &ic::REFRESH } else { &ic::PLAY },
                if failed { "Retry" } else { "Resume" },
                ACT_W,
            )
            .key(format!("dl-resume-{id}"))
            .on_press(move |s: &mut App| resume_job(s, id)),
            _ => widgets::icon_button(t, &ic::PAUSE_OUTLINE, "Pause", ACT_W)
                .key(format!("dl-pause-{id}"))
                .on_press(move |s: &mut App| pause(s, id)),
        }
    };
    let mut items = Vec::new();
    if lost {
        items.push(crate::ui::library::MoreItem {
            key: "redownload",
            glyph: &ic::DOWNLOAD,
            label: "Redownload".into(),
            danger: false,
            run: std::rc::Rc::new(move |s: &mut App, _: &mut Tx| redownload(s, id)),
        });
        items.push(crate::ui::library::MoreItem {
            key: "locate",
            glyph: &ic::FOLDER,
            label: "Locate…".into(),
            danger: false,
            run: std::rc::Rc::new(move |_: &mut App, tx: &mut Tx| locate(tx, id, audio)),
        });
    }
    if let Some(dir) = file
        .as_deref()
        .and_then(Path::parent)
        .map(Path::to_path_buf)
    {
        items.push(crate::ui::library::MoreItem {
            key: "folder",
            glyph: &ic::FOLDER,
            label: "Show in folder".into(),
            danger: false,
            run: std::rc::Rc::new(move |_: &mut App, tx: &mut Tx| open_folder(tx, &dir)),
        });
    }
    items.push(crate::ui::library::MoreItem {
        key: "remove",
        glyph: &ic::CLOSE,
        label: if done {
            "Remove from list".into()
        } else {
            "Cancel and remove".into()
        },
        danger: false,
        run: std::rc::Rc::new(move |s: &mut App, _: &mut Tx| remove(s, id, false)),
    });
    if file.is_some() {
        items.push(crate::ui::library::MoreItem {
            key: "delete",
            glyph: &ic::TRASH,
            label: "Delete file".into(),
            danger: true,
            run: std::rc::Rc::new(move |s: &mut App, _: &mut Tx| remove(s, id, true)),
        });
    }
    let more = crate::ui::library::overflow(
        app,
        &format!("dl-more-{id}"),
        "More download actions",
        items,
    );
    let play_path = file.clone();
    let play_media = media.clone();
    let mut r = row()
        .key(format!("job-{id}"))
        .label(j.media.title.as_str())
        .w_full()
        .h(if reason.is_some() { DL_ROW_H + 18.0 } else { DL_ROW_H })
        .px(10.0)
        .gap(14.0)
        .center_y()
        .radius(sz::R_MD)
        .hover(t.hover)
        .hover_group()
        .transition(Transition::offset(0.0, 10.0).combined(Transition::opacity()))
        .child(crate::ui::library::row_art(app, &media, false))
        .child(title)
        .child(el().w(STATUS_W).child(status))
        .child(
            el().w(SIZE_W)
                .items_end()
                .child(text(size).font(ty::NUM).color(t.muted)),
        )
        .child(main)
        .child(more)
        .child(
            el().key(format!("job-{id}-sep"))
                .pin(Some(10.0), None, Some(10.0), Some(0.0))
                .h(1.0)
                .fill(t.hairline.alpha(0.6))
                .inert(),
        );
    if done && play_path.is_some() {
        r = r
            .cursor(rune::Cursor::Pointer)
            .on_press(move |s: &mut App| {
                if let Some(p) = &play_path {
                    let mut m = play_media.clone();
                    m.url = p.to_string_lossy().into_owned();
                    play_local(s, m, audio);
                }
            });
    }
    r
}

/// Whether a job is moving bytes it can measure: only then does it get a filling bar.
fn measurable(j: &Job) -> bool {
    j.state == JobState::Downloading && j.progress.fraction().is_some()
}

/// Whether a job is busy without a measure (waiting its turn, preparing, merging, converting):
/// a sweeping bar says "working" without claiming a percentage.
fn working(j: &Job) -> bool {
    matches!(
        j.state,
        JobState::Queued | JobState::Resolving | JobState::Merging | JobState::Converting
    ) || (j.state == JobState::Downloading && j.progress.fraction().is_none())
}

fn status_cell(app: &App, j: &Job) -> El {
    let t = &app.theme;
    let failed = j.state == JobState::Error || missing(j);
    let label = if missing(j) {
        "File missing".to_owned()
    } else {
        state_label(j)
    };
    let mut words = text(label)
        .font(ty::SMALL)
        .color(if failed { t.error } else { t.muted })
        .max_lines(1);
    if let (true, Some(raw)) = (j.state == JobState::Error, j.error.as_deref()) {
        words = words.help(raw);
    }
    let mut c = col().w(STATUS_W).gap(6.0).child(words);
    if measurable(j) {
        let frac = j.progress.fraction().unwrap_or(0.0) as f32;
        c = c.child(
            el().w(STATUS_W - 12.0)
                .h(4.0)
                .radius(2.0)
                .fill(t.overlay)
                .child(
                    el().w_frac(frac.clamp(0.0, 1.0))
                        .h(4.0)
                        .radius(2.0)
                        .fill(t.accent)
                        .motion(rune::tok::motion::GLIDE),
                ),
        );
    } else if working(j) {
        c = c.child(indeterminate(t, STATUS_W - 12.0, &j.id.to_string()));
    }
    c
}

/// Busy, no percentage: the whole track pulses softly, so it never reads as a part-filled bar.
fn indeterminate(t: &crate::theme::Theme, w: f32, key: &str) -> El {
    el().key(format!("dl-sweep-{key}"))
        .w(w)
        .h(4.0)
        .radius(2.0)
        .fill(t.accent.alpha(0.45))
        .cycle(widgets::PULSE)
}

fn play_local(app: &mut App, media: Media, audio: bool) {
    crate::player::session::play(
        app,
        media,
        crate::player::session::PlayOptions {
            audio: Some(audio),
            context: crate::player::session::Context::None,
            ..Default::default()
        },
    );
}

/// Opens `dir` in the file manager. `Url::from_directory_path` writes a valid `file:///` URL
/// on every platform: `file:///C:/Users/…` on Windows, with spaces and `#` percent-encoded.
fn open_folder(tx: &mut Tx, dir: &Path) {
    if let Ok(url) = url::Url::from_directory_path(dir) {
        let _ = tx.open_url(url.as_str());
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn failures_read_as_plain_language() {
        assert_eq!(
            friendly_error(Some(
                "HTTP 403: the stream URL expired before the download finished"
            )),
            "Link expired. Retry to fetch a fresh one"
        );
        assert_eq!(friendly_error(None), "Couldn’t download. Try again");
        assert_eq!(
            friendly_error(Some("No space left on device")),
            "Not enough disk space"
        );
    }

    #[test]
    fn byte_sizes_read_naturally() {
        assert_eq!(bytes(1_500), "2 kB");
        assert_eq!(bytes(12_300_000), "12.3 MB");
        assert_eq!(bytes(2_000_000_000), "2.0 GB");
    }
}
