// Zaparoo Frontend
// Copyright (c) 2026 Wizzo Pty Ltd and the Zaparoo Project contributors.
// SPDX-License-Identifier: LicenseRef-PolyForm-Noncommercial-1.0.0
//
// Display changes that can lose the picture, and the way back from them.
// Every such change first records the settings in use. The frontend that
// starts on the new settings asks whether to keep them, and goes back when
// nobody answers. A power cycle before an answer goes back too, since it is
// what someone with a blank screen does. Main records changes made in its own
// menu the same way (`zaparoo_core::display_record`).

use crate::router::{close_dialog, lock, open_dialog, Ctx};
use crate::{App, DialogButton, DialogKind, Overlays, Shell};
use slint::ComponentHandle as _;
use std::cell::RefCell;
use std::io::Write as _;
use std::path::{Path, PathBuf};
use std::sync::{PoisonError, RwLock};
use std::time::Duration;
use zaparoo_core::display_record::{parse_crt_state, verdict, DisplaySettings, Record, Verdict};
use zaparoo_core::persist::SettingsState;

const CRT_STATE: &str = "zaparoo_launcher_crt.bin";
const HD_STATE: &str = "zaparoo_launcher_hdcrt.bin";
const RECORD: &str = "zaparoo_display_previous.txt";

/// The question's clock. It counts its own ticks, so time the interface spends
/// stalled does not run out on the user.
const TICK: Duration = Duration::from_millis(250);
const TICKS_A_SECOND: u32 = 4;
/// How long the question waits for an answer: 15 seconds.
const ANSWER_TICKS: u32 = 15 * TICKS_A_SECOND;

/// What the Main that started this process can do for the display, read once
/// at startup.
#[derive(Debug, Clone, Default)]
pub struct Host {
    /// Where Main keeps its state files; `None` off `MiSTer`.
    pub config_dir: Option<PathBuf>,
    /// Main sets up the 468-pixel rasters.
    pub crt_aspect: bool,
    /// Main offers the 540p output.
    pub hd_crt: bool,
    /// The 540p output is on.
    pub hd_crt_on: bool,
}

static HOST: RwLock<Host> = RwLock::new(Host {
    config_dir: None,
    crt_aspect: false,
    hd_crt: false,
    hd_crt_on: false,
});

pub fn host() -> Host {
    HOST.read().unwrap_or_else(PoisonError::into_inner).clone()
}

pub fn set_host(host: Host) {
    *HOST.write().unwrap_or_else(PoisonError::into_inner) = host;
}

/// The names in Main's capability file: `<version> <pid> <name>...`. A dead
/// pid is a file left by a Main that is gone.
fn capabilities(text: &str, alive: impl Fn(&str) -> bool) -> Vec<&str> {
    let mut words = text.split_whitespace();
    let _version = words.next();
    if words.next().is_some_and(alive) {
        words.collect()
    } else {
        Vec::new()
    }
}

/// Read what Main offers. Call before anything asks for the CRT raster.
#[cfg(feature = "mister")]
pub fn detect_host() {
    let text = std::fs::read_to_string("/tmp/zaparoo_main").unwrap_or_default();
    let names = capabilities(&text, |pid| Path::new("/proc").join(pid).exists());
    let config_dir = PathBuf::from("/media/fat/config");
    let hd_crt = names.contains(&"hd_crt");
    set_host(Host {
        crt_aspect: names.contains(&"crt_aspect"),
        hd_crt,
        hd_crt_on: hd_crt && std::fs::read(config_dir.join(HD_STATE)).is_ok_and(|v| v == [1]),
        config_dir: Some(config_dir),
    });
}

/// Whether the CRT raster is the wide one. An older Main or menu core has no
/// such raster, whatever the setting says.
pub fn crt_wide(settings: &SettingsState) -> bool {
    host().crt_aspect
        && zaparoo_core::config::crt_wide(&settings.crt_video_standard, &settings.crt_aspect)
}

fn settings_in_use(crt_enabled: bool, settings: &SettingsState) -> DisplaySettings {
    DisplaySettings {
        crt_enabled,
        crt_standard: zaparoo_core::config::normalize_crt_video_standard(
            &settings.crt_video_standard,
        ),
        crt_aspect: zaparoo_core::config::normalize_crt_aspect(&settings.crt_aspect),
        hd_crt: host().hd_crt_on,
        resolution: Some(settings.resolution.clone()),
    }
}

/// The settings this process runs on.
pub fn current(ctx: &Ctx) -> DisplaySettings {
    settings_in_use(ctx.crt_enabled, &lock(&ctx.shared).persist.settings)
}

/// Write a file that must survive the power going off straight after.
fn write_durable(path: &Path, bytes: &[u8]) -> std::io::Result<()> {
    let mut file = std::fs::File::create(path)?;
    file.write_all(bytes)?;
    file.sync_all()?;
    // A new file's name is its folder's to keep.
    path.parent()
        .map_or(Ok(()), |dir| std::fs::File::open(dir)?.sync_all())
}

fn boot_id() -> std::io::Result<String> {
    Ok(std::fs::read_to_string("/proc/sys/kernel/random/boot_id")?
        .trim()
        .to_string())
}

fn read_record(dir: &Path) -> Option<Record> {
    let text = std::fs::read_to_string(dir.join(RECORD)).ok()?;
    let record = Record::parse(&text);
    if record.is_none() {
        tracing::warn!("discarding an unreadable display record");
        forget();
    }
    record
}

/// Keep `now` to go back to. A record from this boot is older and unanswered,
/// so it is the picture the user last had, and it stays. Whether this wrote
/// one.
fn remember(now: DisplaySettings) -> std::io::Result<bool> {
    let Some(dir) = host().config_dir else {
        return Ok(false);
    };
    let boot = boot_id()?;
    if read_record(&dir).is_some_and(|record| record.boot == boot) {
        return Ok(false);
    }
    let record = Record {
        boot,
        settings: now,
    };
    let path = dir.join(RECORD);
    write_durable(&path, record.to_text().as_bytes()).inspect_err(|_| {
        // Cut short, it would go back to nothing.
        let _ = std::fs::remove_file(&path);
    })?;
    Ok(true)
}

/// Drop the record: the settings in use are the ones to keep. Whether it is
/// gone.
fn forget() -> bool {
    let Some(dir) = host().config_dir else {
        return true;
    };
    match std::fs::remove_file(dir.join(RECORD)) {
        Ok(()) => {
            // Else a power cut brings the record back, and with it the old
            // settings.
            let _ = std::fs::File::open(&dir).and_then(|dir| dir.sync_all());
            true
        }
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => true,
        Err(e) => {
            tracing::warn!("could not remove the display record: {e}");
            false
        }
    }
}

/// Write the state files Main sets the output up from.
fn write_state(next: &DisplaySettings) -> std::io::Result<()> {
    let host = host();
    let Some(dir) = &host.config_dir else {
        return Ok(());
    };
    write_durable(&dir.join(CRT_STATE), &next.crt_state())?;
    let hd = dir.join(HD_STATE);
    // Out of reach, 540p stays as it was set, but never on beside CRT mode:
    // leaving CRT mode would then turn it on without its warning.
    if host.hd_crt || (next.crt_enabled && hd.exists()) {
        write_durable(&hd, &[u8::from(next.hd_crt)])?;
    }
    Ok(())
}

/// Whether Main draws CRT mode in the standard and shape the config names. They
/// part when only one of the two files took a change. With CRT mode off, Main's
/// pair is unused and may be an old one.
fn main_agrees(dir: &Path, now: &DisplaySettings) -> bool {
    std::fs::read(dir.join(CRT_STATE)).map_or(true, |bytes| {
        let (on, standard, aspect) = parse_crt_state(&bytes);
        !on || (standard, aspect) == (now.crt_standard, now.crt_aspect)
    })
}

fn store(settings: &mut SettingsState, next: &DisplaySettings) {
    settings.crt_video_standard = next.crt_standard.to_string();
    settings.crt_aspect = next.crt_aspect.to_string();
    if let Some(resolution) = &next.resolution {
        settings.resolution.clone_from(resolution);
    }
}

/// How a switch to new display settings went.
enum Switched {
    Restarting,
    /// It failed, and every file holds the old settings again.
    Undone,
    /// It failed, and so did putting the old settings back.
    Mixed,
}

/// Save `next` and restart on it: through Main when the output changes, on
/// our own when only the frontend's drawing size does.
fn switch(ctx: &Ctx, now: &DisplaySettings, next: &DisplaySettings) -> Switched {
    let through_main = next.needs_main(now);
    let config = || std::fs::read(&ctx.config_path).ok();
    let config_before = config();
    store(&mut lock(&ctx.shared).persist.settings, next);
    let mut saved = crate::settings::try_save(ctx);
    let mut state_undone = true;
    if saved && through_main {
        if let Err(e) = write_state(next) {
            tracing::warn!("could not write the display state: {e}");
            // One of the two files may have changed already.
            state_undone = write_state(now).is_ok();
            saved = false;
        }
    }
    if !saved {
        store(&mut lock(&ctx.shared).persist.settings, now);
        // A save can fail after the new file is in place, so look at the file.
        let config_undone = crate::settings::try_save(ctx) || config() == config_before;
        return if state_undone && config_undone {
            Switched::Undone
        } else {
            Switched::Mixed
        };
    }
    if through_main {
        crate::request_main_reload();
    } else {
        crate::request_restart();
    }
    Switched::Restarting
}

/// The user confirmed a display change.
pub fn change(ctx: &Ctx, app: &App, next: &DisplaySettings) {
    let now = current(ctx);
    match remember(now.clone()) {
        Ok(recorded) => {
            match switch(ctx, &now, next) {
                Switched::Restarting => return,
                // An older record still has its question to ask.
                Switched::Undone if recorded => {
                    forget();
                }
                // The record stays, so the next start can put the files right.
                Switched::Undone | Switched::Mixed => {}
            }
        }
        Err(e) => tracing::warn!("could not record the display settings: {e}"),
    }
    crate::router::report_action_error(ctx, app, "setting", "");
}

/// What startup does about a record it finds.
#[derive(Debug)]
pub enum Startup {
    Continue,
    /// The first start on changed settings: ask once there is a screen.
    Ask(DisplaySettings),
    /// The old settings are back: start again on them.
    Reload,
}

/// Settle a display record before anything draws. `save` puts restored
/// settings in the config file and says whether it took them. A config that
/// did not load (`config_loaded`) says nothing about the settings in use and
/// cannot take the old ones back, so the record waits for one that does.
pub fn startup(
    config_loaded: bool,
    crt_enabled: bool,
    settings: &mut SettingsState,
    save: impl Fn(&SettingsState) -> bool,
) -> Startup {
    let Some(dir) = host().config_dir else {
        return Startup::Continue;
    };
    if !config_loaded {
        return Startup::Continue;
    }
    let Some(record) = read_record(&dir) else {
        return Startup::Continue;
    };
    let now = settings_in_use(crt_enabled, settings);
    // With no boot to compare, asking is the answer that changes nothing.
    let boot = boot_id().unwrap_or_else(|_| record.boot.clone());
    let verdict = if main_agrees(&dir, &now) {
        verdict(&record, &now, &boot)
    } else {
        // Half a change is not one to ask about.
        Verdict::Restore
    };
    match verdict {
        Verdict::Discard => {
            forget();
            Startup::Continue
        }
        Verdict::Ask => Startup::Ask(record.settings),
        Verdict::Restore => {
            tracing::info!(from = ?now, to = ?record.settings, "display change was never confirmed");
            if !restore(settings, &now, &record.settings, save) {
                // The record stays, and the next start tries again.
                return Startup::Continue;
            }
            // Last, so a power cut above starts the restore over. A record
            // that will not go is no loop: the next start finds its settings
            // in use and discards it.
            forget();
            Startup::Reload
        }
    }
}

/// Put `previous` back in the config file and Main's state files, or in
/// neither.
fn restore(
    settings: &mut SettingsState,
    now: &DisplaySettings,
    previous: &DisplaySettings,
    save: impl Fn(&SettingsState) -> bool,
) -> bool {
    store(settings, previous);
    if save(settings) {
        match write_state(previous) {
            Ok(()) => return true,
            Err(e) => tracing::warn!("could not restore the display state: {e}"),
        }
        // One of the two files may have changed already.
        let _ = write_state(now);
        store(settings, now);
        save(settings);
    } else {
        store(settings, now);
    }
    false
}

struct Question {
    previous: DisplaySettings,
    /// Counts down from when the question first shows.
    ticks_left: u32,
    timer: slint::Timer,
}

thread_local! {
    static QUESTION: RefCell<Option<Question>> = const { RefCell::new(None) };
}

/// Ask whether to keep the picture, as soon as there is one.
pub fn ask(ctx: &Ctx, app: &App, previous: DisplaySettings) {
    let timer = slint::Timer::default();
    let (tick_ctx, weak) = (ctx.clone(), app.as_weak());
    timer.start(slint::TimerMode::Repeated, TICK, move || {
        if let Some(app) = weak.upgrade() {
            tick(&tick_ctx, &app);
        }
    });
    QUESTION.with_borrow_mut(|slot| {
        *slot = Some(Question {
            previous,
            ticks_left: ANSWER_TICKS,
            timer,
        });
    });
    tick(ctx, app);
}

/// Nothing else may open first: the question is the one with a clock on it.
pub fn asking() -> bool {
    QUESTION.with_borrow(Option::is_some)
}

/// One step of the clock, then show what is left. The first call only shows.
fn tick(ctx: &Ctx, app: &App) {
    let shell = app.global::<Shell>();
    if shell.get_boot_curtain() || shell.get_dormant() {
        return;
    }
    let Some(ticks) = QUESTION.with_borrow_mut(|slot| {
        let question = slot.as_mut()?;
        let left = question.ticks_left;
        question.ticks_left = left.saturating_sub(1);
        Some(left)
    }) else {
        return;
    };
    let overlays = app.global::<Overlays>();
    if ticks == 0 {
        // A press made in time is still showing: its answer counts.
        if overlays.get_dialog_kind() == DialogKind::KeepPicture
            && crate::press_feedback::pressing_dialog(app)
        {
            return;
        }
        tracing::info!("nobody kept the new display settings");
        answered(ctx, app, false);
        return;
    }
    // The last second reads 1, not 0.
    let seconds = ticks.div_ceil(TICKS_A_SECOND).to_string();
    if overlays.get_dialog_open() {
        // Something else holds the dialog; the clock runs on under it.
        if overlays.get_dialog_kind() == DialogKind::KeepPicture
            && overlays.get_dialog_arg() != seconds.as_str()
        {
            overlays.set_dialog_arg(seconds.into());
        }
        return;
    }
    open_dialog(
        app,
        DialogKind::KeepPicture,
        "",
        &seconds,
        &[DialogButton::Revert, DialogButton::Keep],
        0,
    );
}

/// The question was answered, or ran out of time.
pub fn answered(ctx: &Ctx, app: &App, keep: bool) {
    let Some(question) = QUESTION.with_borrow_mut(Option::take) else {
        return;
    };
    // Dropping a timer inside its own callback is allowed; stopping it first
    // says so.
    question.timer.stop();
    if app.global::<Overlays>().get_dialog_kind() == DialogKind::KeepPicture {
        close_dialog(app);
    }
    if keep {
        if !forget() {
            // With its record left, the next power cycle would undo the
            // answer: say so, and ask again once the error is read.
            crate::router::report_action_error(ctx, app, "setting", "");
            ask(ctx, app, question.previous);
        }
        return;
    }
    let now = current(ctx);
    if matches!(switch(ctx, &now, &question.previous), Switched::Restarting) {
        forget();
    } else {
        crate::router::report_action_error(ctx, app, "setting", "");
    }
}

#[cfg(test)]
#[allow(
    clippy::unwrap_used,
    clippy::panic,
    reason = "a failed file operation or an unwanted save fails the test"
)]
mod tests {
    use super::*;
    use std::cell::Cell;

    // nextest gives every test its own process, so the host is theirs alone.
    fn device() -> tempfile::TempDir {
        let dir = tempfile::tempdir().unwrap();
        set_host(Host {
            config_dir: Some(dir.path().to_path_buf()),
            crt_aspect: true,
            hd_crt: true,
            hd_crt_on: false,
        });
        dir
    }

    fn write_record(dir: &Path, boot: &str, settings: DisplaySettings) {
        let record = Record {
            boot: boot.into(),
            settings,
        };
        std::fs::write(dir.join(RECORD), record.to_text()).unwrap();
    }

    #[test]
    fn capabilities_need_a_live_main() {
        let line = "1 412 cheat crt_aspect hd_crt\n";
        assert_eq!(
            capabilities(line, |pid| pid == "412"),
            ["cheat", "crt_aspect", "hd_crt"]
        );
        assert!(capabilities(line, |_| false).is_empty());
        assert!(capabilities("", |_| true).is_empty());
    }

    #[test]
    fn the_wide_raster_needs_a_main_that_has_it() {
        let mut settings = SettingsState {
            crt_aspect: "16:9".into(),
            ..SettingsState::default()
        };
        assert!(!crt_wide(&settings));
        let _dir = device();
        assert!(crt_wide(&settings));
        settings.crt_video_standard = "480i".into();
        assert!(!crt_wide(&settings));
    }

    #[test]
    fn a_power_cycle_brings_the_old_settings_back_once() {
        let dir = device();
        let mut settings = SettingsState::default();
        let before = settings_in_use(false, &settings);
        write_record(dir.path(), "an earlier boot", before);
        settings.crt_video_standard = "pal".into();
        settings.resolution = "1280x720".into();
        let saved = Cell::new(false);
        let outcome = startup(true, true, &mut settings, |_| {
            saved.set(true);
            true
        });
        assert!(matches!(outcome, Startup::Reload));
        assert!(saved.get());
        assert_eq!(settings.crt_video_standard, "ntsc");
        assert_eq!(settings.resolution, "");
        assert_eq!(
            std::fs::read(dir.path().join(CRT_STATE)).unwrap(),
            [0, 0, 0]
        );
        assert_eq!(std::fs::read(dir.path().join(HD_STATE)).unwrap(), [0]);
        assert!(!dir.path().join(RECORD).exists());
        assert!(matches!(
            startup(true, false, &mut settings, |_| panic!(
                "nothing left to restore"
            )),
            Startup::Continue
        ));
    }

    #[test]
    fn the_first_start_on_new_settings_asks() {
        let dir = device();
        let mut settings = SettingsState::default();
        let before = settings_in_use(false, &settings);
        write_record(dir.path(), &boot_id().unwrap(), before.clone());
        let outcome = startup(true, true, &mut settings, |_| panic!("nothing to save"));
        assert!(matches!(outcome, Startup::Ask(previous) if previous == before));
        assert!(dir.path().join(RECORD).exists());
        // Switched back by hand: there is nothing to ask.
        assert!(matches!(
            startup(true, false, &mut settings, |_| panic!("nothing to save")),
            Startup::Continue
        ));
        assert!(!dir.path().join(RECORD).exists());
    }

    /// Main's standard goes stale while CRT mode is off, and is no reason to
    /// throw a new resolution away.
    #[test]
    fn a_standard_out_of_use_does_not_undo_a_change() {
        let dir = device();
        std::fs::write(dir.path().join(CRT_STATE), [0, 0]).unwrap();
        let mut settings = SettingsState {
            crt_video_standard: "pal".into(),
            ..SettingsState::default()
        };
        write_record(
            dir.path(),
            &boot_id().unwrap(),
            settings_in_use(false, &settings),
        );
        settings.resolution = "1280x720".into();
        let outcome = startup(true, false, &mut settings, |_| panic!("nothing to save"));
        assert!(matches!(outcome, Startup::Ask(_)), "{outcome:?}");
    }

    #[test]
    fn an_unanswered_record_keeps_the_oldest_settings() {
        let dir = device();
        let first = settings_in_use(false, &SettingsState::default());
        remember(first.clone()).unwrap();
        remember(settings_in_use(true, &SettingsState::default())).unwrap();
        assert_eq!(read_record(dir.path()).unwrap().settings, first);
        // One left from another boot is stale and is replaced.
        write_record(dir.path(), "an earlier boot", first);
        let now = settings_in_use(true, &SettingsState::default());
        remember(now.clone()).unwrap();
        assert_eq!(read_record(dir.path()).unwrap().settings, now);
    }

    #[test]
    fn a_broken_record_is_dropped() {
        let dir = device();
        std::fs::write(dir.path().join(RECORD), "boot 1\ncrt 1").unwrap();
        assert!(read_record(dir.path()).is_none());
        assert!(!dir.path().join(RECORD).exists());
    }
}
