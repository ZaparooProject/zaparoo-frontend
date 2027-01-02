// Zaparoo Frontend
// Copyright (c) 2026 Wizzo Pty Ltd and the Zaparoo Project contributors.
// SPDX-License-Identifier: LicenseRef-PolyForm-Noncommercial-1.0.0
//
// The Settings screen driver: builds each page from
// `zaparoo_app::settings`, pushes the rows and the root grid into
// `SettingsView`, and applies what the user changes (persisting to the
// state file and mirroring the durable half into `frontend.toml`).

use std::sync::Arc;

use slint::{ComponentHandle, ModelRc, SharedString, VecModel};
use zaparoo_app::branding::HeaderLogo;
use zaparoo_app::screensaver::{self, Artwork, Bouncing, Games, Style};
use zaparoo_app::settings::{self as rules, Control, Row};
use zaparoo_app::sounds::Level;
use zaparoo_core::input_actions::actions;
use zaparoo_core::persist;

use crate::navigation::EntryMode;
use crate::router::{lock, Ctx, ListContext, PendingRestart};
use crate::{App, GridCell, SettingsInput, SettingsRow, SettingsView};

/// Whether `RetroAchievements` is ready to play, and the systems whose own
/// default launcher keeps a `RetroAchievements` preference from reaching
/// them (only while the preference names `RetroAchievements`).
fn ra_state(shared: &crate::router::Shared) -> (bool, Vec<String>) {
    use zaparoo_app::launcher_preference::{self as prefs, LauncherRef};
    let launchers: Vec<LauncherRef<'_>> = shared
        .launchers
        .iter()
        .map(|l| LauncherRef {
            id: &l.id,
            system_id: &l.system_id,
            system_name: &l.system_name,
            groups: &l.groups,
            available: l.available,
        })
        .collect();
    let installed = zaparoo_app::retro_achievements::installed(
        shared.ra.ra_main,
        shared.ra.ini_ra,
        prefs::ra_installed(&launchers),
    );
    let preferred = shared
        .launcher_preference
        .as_deref()
        .is_some_and(|list| prefs::contains(list, prefs::RETRO_ACHIEVEMENTS));
    let conflicts = if preferred {
        let defaults: Vec<(&str, &str)> = shared
            .system_defaults
            .iter()
            .map(|d| (d.system.as_str(), d.launcher.as_str()))
            .collect();
        prefs::ra_conflicts(&launchers, &defaults)
    } else {
        Vec::new()
    };
    (installed, conflicts)
}

/// The root tiles this machine shows.
pub(crate) fn root_pages(ctx: &Ctx) -> Vec<&'static rules::Page> {
    rules::root_pages(
        crate::retro_achievements::available(),
        ctx.folders.available(),
    )
    .collect()
}

/// What the registry needs to know about this machine.
pub(crate) fn inputs(ctx: &Ctx) -> rules::Inputs {
    // One lock for all of it: a guard held across the struct literal is
    // still held when a second `lock` in it runs, which deadlocks.
    let (
        (can_link_online, online_linked),
        online_backup,
        launcher_preference,
        ra_logged_in,
        ra_installed,
        ra_conflict,
        background_active,
        background_custom,
        header_logo_custom,
        (screensaver_bounces, screensaver_game_art, screensaver_slideshow),
    ) = {
        let shared = lock(&ctx.shared);
        let (installed, conflicts) = ra_state(&shared);
        let online = &shared.online;
        (
            (online.available, online.linked),
            rules::Inputs {
                online_auto_backup: online.auto_backup.is_some(),
                online_backup_manual: online.backup_schedule == "manual",
                online_backup_running: online.activity.is_running(),
                online_backup_protection: online.protection.is_some(),
                online_backup_last_attempt: online.last_attempt.is_some(),
                ..rules::Inputs::default()
            },
            shared.launcher_preference.is_some(),
            shared.ra.cfg.logged_in(),
            installed,
            !conflicts.is_empty(),
            crate::background::Settings::from_state(&shared.persist.settings).active(),
            !shared.persist.settings.background_image.is_empty(),
            HeaderLogo::parse(&shared.persist.settings.header_logo) == HeaderLogo::Custom,
            {
                let style = Style::parse(&shared.persist.settings.screensaver_style);
                let bouncing = Bouncing::parse(&shared.persist.settings.screensaver_bouncing);
                (
                    matches!(style, Style::Bouncing | Style::Random),
                    screensaver::uses_game_art(style, bouncing),
                    style == Style::Slideshow,
                )
            },
        )
    };
    let rotated = crate::games::rotated(&lock(&ctx.shared));
    let (setup_folders, setup_apps, setup_missing) = crate::device_setup::list_sizes(ctx);
    let display = crate::display_revert::host();
    let mut inputs = rules::Inputs {
        background_active,
        background_custom,
        header_logo_custom,
        screensaver_bounces,
        screensaver_game_art,
        screensaver_slideshow,
        launcher_preference,
        retro_achievements: crate::retro_achievements::available(),
        ra_logged_in,
        ra_installed,
        ra_conflict,
        can_pick_folder: ctx.folders.available(),
        // Beside the setup page's list of emulators, a scan with nothing to
        // look in is not worth a row.
        can_scan_launchers: ctx.launcher_scan.available()
            && !(ctx.folders.available()
                && ctx.launcher_scan.status().0 == crate::ActionStatus::LauncherUnavailable),
        can_request_playtime_access: ctx.playtime_access.available(),
        can_request_home: ctx.home_screen.available(),
        setup_folders,
        setup_apps,
        setup_missing,
        setup_leading: crate::device_setup::leading(ctx),
        can_link_online,
        online_linked,
        online_auto_backup: online_backup.online_auto_backup,
        online_backup_manual: online_backup.online_backup_manual,
        online_backup_running: online_backup.online_backup_running,
        online_backup_protection: online_backup.online_backup_protection,
        online_backup_last_attempt: online_backup.online_backup_last_attempt,
        is_mister: ctx.is_mister,
        crt_enabled: ctx.crt_enabled,
        crt_aspect: display.crt_aspect,
        hd_crt_offered: display.hd_crt,
        hd_crt: display.hd_crt_on,
        rotated,
        debug_build: cfg!(debug_assertions),
        log_upload: ctx.log_uploader.is_some(),
        menu_sounds: ctx.sounds.available(),
        screen_reader: crate::speech::offered(ctx),
        ..rules::Inputs::default()
    };
    {
        let shared = lock(&ctx.shared);
        inputs.crt_480i = shared.persist.settings.crt_video_standard == "480i";
        shared.controllers.fill_inputs(&mut inputs);
        crate::core_settings::fill_inputs(&shared, &mut inputs);
    }
    inputs
}

/// The canonical value a picker row currently holds.
fn current_value(ctx: &Ctx, id: &str) -> String {
    let shared = lock(&ctx.shared);
    let s = &shared.persist.settings;
    match id {
        "orientation" => s.orientation.clone(),
        "resolution" => s.resolution.clone(),
        "interfaceProfile" => s.interface_profile.clone(),
        "crtVideoStandard" => s.crt_video_standard.clone(),
        "crtAspect" => s.crt_aspect.clone(),
        "screensaverTimeout" => s.screensaver_timeout.clone(),
        "screensaverStyle" => Style::parse(&s.screensaver_style).token().to_string(),
        "screensaverBouncing" => Bouncing::parse(&s.screensaver_bouncing).token().to_string(),
        "screensaverGames" => Games::parse(&s.screensaver_games).token().to_string(),
        "screensaverArtwork" => Artwork::parse(&s.screensaver_artwork).token().to_string(),
        "systemsLayout" => s.systems_browse_layout.clone(),
        "gamesLayout" => s.games_browse_layout.clone(),
        "systemLogoStyle" => s.system_logo_style.clone(),
        "colorScheme" => s.color_scheme.clone(),
        "colorIntensity" => s.color_intensity.clone(),
        "menuSounds" => Level::parse(&s.menu_sounds).token().to_string(),
        "speechSpeed" => s.speech_speed.clone(),
        "speechPitch" => s.speech_pitch.clone(),
        "speechVolume" => s.speech_volume.clone(),
        "speechDetail" => s.speech_detail.clone(),
        "mediaImageType" => s.media_image_type.clone(),
        "listLeftRight" => s.list_left_right.clone(),
        "detailPaneSide" => s.detail_pane_side.clone(),
        "detailPaneSidePortrait" => s.detail_pane_side_portrait.clone(),
        "hubTileSize" => zaparoo_app::sizing::TileSize::from_token(&s.hub_tile_size)
            .token()
            .to_string(),
        "gridTileSize" => zaparoo_app::sizing::TileSize::from_token(&s.grid_tile_size)
            .token()
            .to_string(),
        "gameBackground" => s.game_background.clone(),
        "backgroundListStyle" => s.background_list_style.clone(),
        "backgroundBlur" => s.background_blur.to_string(),
        "backgroundDim" => s.background_dim.to_string(),
        "backgroundImage" => s.background_image.clone(),
        "backgroundSource" => zaparoo_app::background::source(&s.background_image).to_string(),
        "headerLogo" => HeaderLogo::parse(&s.header_logo).token().to_string(),
        "headerLogoImage" => s.header_logo_image.clone(),
        "startScreen" => zaparoo_app::start_screen::StartScreen::parse(&s.start_screen)
            .token()
            .to_string(),
        "language" => s.language.clone(),
        "region" => s.region.clone(),
        "clockFormat" => s.clock_format.clone(),
        "buttonLayout" => s.button_layout.clone(),
        "onlineStatus" => crate::online::status_value(&shared.online).to_string(),
        "onlineWarp" => crate::online::warp_value(&shared.online).to_string(),
        "onlineBackupSchedule" => shared.online.backup_schedule.clone(),
        "onlineRemoteStatus" => crate::online::remote_status_value(&shared.online).to_string(),
        "onlineBackupActivity" => crate::online::activity_value(&shared.online).to_string(),
        "onlineBackupProtection" => crate::online::protection_value(&shared.online).to_string(),
        "onlineBackupRecoveryPoints" => shared
            .online
            .protection
            .as_ref()
            .map_or(0, |p| p.recovery_points)
            .to_string(),
        "onlineBackupLastAttempt" => crate::online::attempt_value(&shared.online).to_string(),
        "raPopupPosition" => shared.ra.cfg.popup_position.token().to_string(),
        "raAccount" => if shared.ra.cfg.logged_in() {
            "loggedIn"
        } else {
            "loggedOut"
        }
        .to_string(),
        _ => crate::core_settings::current_value(&shared, id).unwrap_or_default(),
    }
}

/// The name a value row reads its value with: the linked device, the
/// `RetroAchievements` user, or the systems a conflict is about.
fn value_name(ctx: &Ctx, id: &str) -> SharedString {
    let shared = lock(&ctx.shared);
    match id {
        "onlineStatus" => shared.online.device_name.clone().unwrap_or_default().into(),
        "onlineBackupLastAttempt" => shared
            .online
            .last_attempt
            .as_ref()
            .map(|a| zaparoo_app::online_lists::short_time(&a.at))
            .unwrap_or_default()
            .into(),
        "raAccount" => shared.ra.cfg.username.as_str().into(),
        "raConflict" => ra_state(&shared).1.join(", ").into(),
        // A user scheme and a chosen image are named as written.
        "colorScheme" => {
            let id = zaparoo_app::palette::effective_id(&shared.persist.settings.color_scheme);
            zaparoo_app::palette::custom_name(id)
                .unwrap_or_default()
                .into()
        }
        "backgroundImage" => {
            crate::background::setting_name(&shared.persist.settings.background_image).into()
        }
        "headerLogoImage" => {
            crate::background::setting_name(&shared.persist.settings.header_logo_image).into()
        }
        _ => crate::core_settings::value_name(&shared, id).unwrap_or_default(),
    }
}

/// The off/mixed/on reading of a tri-toggle row.
fn tri_toggle_value(ctx: &Ctx, id: &str) -> &'static str {
    use zaparoo_app::online_settings::TriState;
    if id != "onlineAllFeatures" {
        return "off";
    }
    let shared = lock(&ctx.shared);
    let warp_available = shared.online.warp_availability == "available";
    match shared.online.features.tri_state(warp_available) {
        TriState::On => "on",
        TriState::Mixed => "mixed",
        TriState::Off => "off",
    }
}

/// Whether a toggle row is on.
fn checked(ctx: &Ctx, id: &str) -> bool {
    let shared = lock(&ctx.shared);
    let s = &shared.persist.settings;
    match id {
        "showHidden" => shared.show_hidden,
        "showOriginalFilenames" => s.show_original_filenames,
        "showTags" => s.show_tags,
        "verticalGamesOnly" => s.vertical_games_only,
        "misterNames" => s.mister_names,
        "reduceMotion" => s.reduce_motion,
        "screenReader" => s.screen_reader,
        "chooseProfileAtStartup" => s.choose_profile_at_startup,
        "showMenuRow" => s.show_menu_row,
        "showHelpBar" => s.show_help_bar,
        "mouseEnabled" => s.mouse_enabled,
        "swapConfirmCancel" => s.swap_confirm_cancel,
        "swapOptionsView" => s.swap_options_view,
        "crtEnabled" => ctx.crt_enabled,
        "hdCrt" => crate::display_revert::host().hd_crt_on,
        "playtimeSync" => shared.online.features.play_history,
        "onlineRemoteControl" => shared.online.features.remote_control,
        "onlineLibrarySync" => shared.online.features.library,
        "onlineCloudBackup" => shared.online.features.cloud_backup,
        "onlineAutoBackup" => shared.online.auto_backup.unwrap_or(false),
        "raLaunchers" => shared.launcher_preference.as_deref().is_some_and(|list| {
            zaparoo_app::launcher_preference::contains(
                list,
                zaparoo_app::launcher_preference::RETRO_ACHIEVEMENTS,
            )
        }),
        _ => crate::core_settings::checked(&shared, id)
            .unwrap_or_else(|| zaparoo_app::retro_achievements::option_checked(&shared.ra.cfg, id)),
    }
}

/// The option list a picker offers: the fixed ones come from the rules,
/// the output modes and the palette from the host.
fn options(ctx: &Ctx, id: &str) -> Vec<String> {
    if let Some(values) = rules::options(id, &inputs(ctx)) {
        return values.into_iter().map(str::to_string).collect();
    }
    match id {
        "resolution" => {
            #[cfg(feature = "mister")]
            let output = crate::mister::video_mode::output_size();
            #[cfg(not(feature = "mister"))]
            let output = None;
            crate::display::resolution_options(output)
        }
        "colorScheme" => zaparoo_app::palette::all_ids()
            .into_iter()
            .map(str::to_string)
            .collect(),
        _ => crate::core_settings::options(&lock(&ctx.shared), id).unwrap_or_default(),
    }
}

/// The value a slider or an image row shows.
fn fill_value(ctx: &Ctx, out: &mut SettingsRow, id: &str) {
    match out.control {
        crate::ControlKind::Slider => {
            let value = current_value(ctx, id);
            (out.cells, out.lit) = slider_cells(id, value.parse().unwrap_or(0));
            out.value = SharedString::from(value.as_str());
        }
        _ if id == "backgroundImage" || id == "headerLogoImage" => {
            out.value = SharedString::from(current_value(ctx, id).as_str());
            out.value_name = value_name(ctx, id);
        }
        // Pair a device names this device the way the others will see it.
        _ if id == "pairDevice" => out.value_name = value_name(ctx, id),
        // The profile being edited shows its name and whether it has a PIN.
        _ if id == "profileName" || id == "profilePin" => {
            out.value = SharedString::from(current_value(ctx, id).as_str());
            out.value_name = value_name(ctx, id);
        }
        _ if id == "controllers" => {
            let connected = lock(&ctx.shared).controllers.connected();
            out.value = SharedString::from(connected.to_string());
        }
        _ => {}
    }
}

/// A slider row's cells and how many are lit.
fn slider_cells(id: &str, value: i32) -> (i32, i32) {
    use zaparoo_app::background::{blur_cells, dim_cells};
    match id {
        "backgroundDim" => dim_cells(value),
        _ => blur_cells(value),
    }
}

/// Step a slider row and show the result at once.
fn step_slider(ctx: &Ctx, app: &App, id: &str, direction: i32) {
    {
        let mut shared = lock(&ctx.shared);
        let s = &mut shared.persist.settings;
        match id {
            "backgroundBlur" => {
                s.background_blur =
                    zaparoo_app::background::step_blur(s.background_blur, direction);
            }
            "backgroundDim" => {
                s.background_dim = zaparoo_app::background::step_dim(s.background_dim, direction);
            }
            _ => return,
        }
    }
    save(ctx, app);
    apply_background(ctx);
    refresh(ctx, app);
}

/// Hand the background its settings as they now stand.
pub(crate) fn apply_background(ctx: &Ctx) {
    let settings = crate::background::Settings::from_state(&lock(&ctx.shared).persist.settings);
    crate::background::apply_settings(settings);
}

/// Set the background image (empty for none), from the picker. The
/// Settings rows that follow it are rebuilt when the browser returns.
pub(crate) fn set_background_image(ctx: &Ctx, app: &App, path: &str) {
    lock(&ctx.shared).persist.settings.background_image = path.to_string();
    save(ctx, app);
    apply_background(ctx);
}

/// The Background image picker: None clears the image at once; Custom
/// image opens the browser to pick one, unless one is already set.
fn pick_background_source(ctx: &Ctx, app: &App, value: &str) {
    let set = !lock(&ctx.shared)
        .persist
        .settings
        .background_image
        .is_empty();
    match value {
        "none" if set => {
            set_background_image(ctx, app, "");
            // The image row and the rows that only shape an image go.
            reseat_to(ctx, app, "backgroundSource");
        }
        "custom" if !set => crate::file_browser::open_background(ctx, app),
        _ => {}
    }
}

/// Show the header logo settings as they now stand, on both heads.
pub(crate) fn apply_header_logo(ctx: &Ctx, app: &App) {
    let (setting, image) = {
        let shared = lock(&ctx.shared);
        let s = &shared.persist.settings;
        (s.header_logo.clone(), s.header_logo_image.clone())
    };
    crate::brand::apply(app, &setting, &image);
}

/// Set the custom header logo image, from the picker.
pub(crate) fn set_header_logo_image(ctx: &Ctx, app: &App, path: &str) {
    lock(&ctx.shared).persist.settings.header_logo_image = path.to_string();
    save(ctx, app);
    apply_header_logo(ctx, app);
}

/// Online said this account cannot change the header logo: put the
/// Zaparoo logo back and save that. Nothing else ever reverts it.
pub(crate) fn enforce_branding(ctx: &Ctx, app: &App) {
    let reverts = {
        let mut shared = lock(&ctx.shared);
        let entitlement = shared.branding;
        let s = &mut shared.persist.settings;
        let reverts = zaparoo_app::branding::reverts(&s.header_logo, entitlement);
        if reverts {
            s.header_logo = HeaderLogo::Zaparoo.token().to_string();
        }
        reverts
    };
    if reverts {
        tracing::info!("header logo: account lacks the feature; showing the Zaparoo logo");
        save(ctx, app);
        apply_header_logo(ctx, app);
    }
}

/// The header logo rows are locked: the device is not linked, or Online
/// said its account does not have the feature. A locked row shows the Pro
/// badge and Accept opens the explanation instead of changing anything.
fn branding_locked(ctx: &Ctx, id: &str) -> bool {
    zaparoo_app::branding::needs_entitlement(id)
        && lock(&ctx.shared).branding == zaparoo_app::branding::Entitlement::No
}

// ---------- Rendering ----------

/// The open page's card geometry at the output scene.
fn page_geometry(app: &App) -> rules::PageGeometry {
    rules::page_geometry(&crate::router::output_scene(app).inputs())
}

/// Push the card's place and bands. The view lays the card out from these,
/// so the band it clips is the viewport the scroll was solved against.
pub(crate) fn push_page_geometry(view: &SettingsView, g: &rules::PageGeometry) {
    view.set_card_y(g.card_y as f32);
    view.set_card_height(g.card_height as f32);
    view.set_card_pad(g.pad as f32);
    view.set_hint_height(g.hint_height as f32);
}

/// `SettingsScreen`'s live caption ladder, including idle totals.
fn action_status(
    ms: &zaparoo_core::store::MediaStatusState,
    id: &str,
) -> (crate::ActionStatus, i32) {
    use crate::ActionStatus;
    match id {
        "updateMediaDb" if ms.optimizing => (ActionStatus::Optimizing, 0),
        "updateMediaDb" if ms.indexing => (
            if ms.paused {
                ActionStatus::Paused
            } else {
                ActionStatus::Running
            },
            0,
        ),
        "updateMediaDb" if ms.total_media > 0 => (ActionStatus::Indexed, ms.total_media),
        "runScraper" if ms.scraping => (
            if ms.scrape_paused {
                ActionStatus::Paused
            } else {
                ActionStatus::Running
            },
            0,
        ),
        "runScraper" if ms.scrape_total_scraped > 0 => {
            (ActionStatus::Imported, ms.scrape_total_scraped)
        }
        _ => (ActionStatus::None, 0),
    }
}

/// A row that stays on its page, dimmed, until something else is done
/// first: an account linked, `RetroAchievements` installed.
fn waits(id: &str, inputs: &rules::Inputs, online_linked: bool) -> bool {
    (rules::needs_online_link(id) && !online_linked)
        || (rules::needs_backup_schedule(id) && inputs.online_backup_manual)
        || (rules::needs_ra_install(id) && !inputs.ra_installed)
}

/// Build the rows of the open page, with their stacked geometry.
#[allow(clippy::too_many_lines, reason = "one arm per kind of Settings row")]
fn rows(ctx: &Ctx, app: &App, page: crate::SettingsPage) -> Vec<SettingsRow> {
    let ms = crate::router::media_state(ctx);
    let index_busy = ms.indexing || ms.optimizing;
    let m = page_geometry(app);
    let (language, online_linked) = {
        let shared = lock(&ctx.shared);
        (
            shared.persist.settings.language.clone(),
            shared.online.linked,
        )
    };
    let inputs = inputs(ctx);
    let mut offset = 0;
    rules::page_rows(page.token(), &inputs)
        .into_iter()
        .map(|row| {
            let mut out = SettingsRow {
                kind: if row.is_field() {
                    crate::RowKind::Field
                } else {
                    crate::RowKind::Header
                },
                id: SharedString::from(row.id()),
                enabled: true,
                y_offset: offset as f32,
                ..Default::default()
            };
            let height = match row {
                Row::Header(_) => m.header_height,
                Row::Item { control, .. } => {
                    out.control = control.into();
                    {
                        let shared = lock(&ctx.shared);
                        shared.controllers.fill_row(row, &mut out);
                        crate::core_settings::fill_item(&shared, row, &mut out);
                    }
                    if crate::device_setup::fill(ctx, row.id(), row.item(), &mut out) {
                        m.setup_row_height()
                    } else {
                        m.row_height
                    }
                }
                Row::Field { id, control } => {
                    out.control = control.into();
                    match control {
                        Control::Toggle => out.checked = checked(ctx, id),
                        Control::Picker | Control::Info | Control::Notice => {
                            out.value = SharedString::from(current_value(ctx, id).as_str());
                            out.value_name = value_name(ctx, id);
                            if let Some(driver) =
                                crate::core_settings::field_driver(&lock(&ctx.shared), id)
                            {
                                out.driver = driver.into();
                            }
                        }
                        Control::Action => {
                            let busy = rules::action_busy(id, index_busy, ms.scraping);
                            out.busy = busy;
                            out.value = SharedString::from(rules::action_label_key(id, busy));
                            let (status, count) = action_status(&ms, id);
                            out.status_key = status;
                            out.status_count =
                                zaparoo_app::format::count(i64::from(count), &language).into();
                            if id == "addGameFolder" {
                                let (status, saved, pending) = ctx.folders.status();
                                // The folders themselves are listed above
                                // the row; it only speaks up otherwise.
                                out.status_key = match status {
                                    crate::ActionStatus::FoldersReady
                                    | crate::ActionStatus::FolderSaved
                                    | crate::ActionStatus::FolderCancelled => {
                                        crate::ActionStatus::None
                                    }
                                    other => other,
                                };
                                out.status_count =
                                    zaparoo_app::format::count(i64::from(saved), &language).into();
                                out.busy = pending;
                                out.enabled = !pending;
                            } else if id == "playtimeAccess" {
                                out.status_key = if ctx.playtime_access.granted() {
                                    crate::ActionStatus::PlaytimeVerified
                                } else {
                                    crate::ActionStatus::PlaytimeUnverified
                                };
                            } else if id == "detectLaunchers" {
                                let (status, detected, pending) = ctx.launcher_scan.status();
                                out.status_key = status;
                                out.number = i32::from(detected);
                                out.status_count =
                                    zaparoo_app::format::count(i64::from(detected), &language)
                                        .into();
                                out.busy = pending;
                                out.enabled = !pending;
                            }
                        }
                        Control::Navigate | Control::Slider => fill_value(ctx, &mut out, id),
                        // A device row is always an item row.
                        Control::Device => {}
                        Control::TriToggle => {
                            out.value = SharedString::from(tri_toggle_value(ctx, id));
                        }
                    }
                    // After the control's own state: an action row sets
                    // `enabled` from whether its job is busy.
                    if waits(id, &inputs, online_linked)
                        || crate::core_settings::refused(&lock(&ctx.shared), id)
                    {
                        out.enabled = false;
                        // Which of its two waits holds Auto Backup back:
                        // the view names the one the user can fix next.
                        if rules::needs_backup_schedule(id) && online_linked {
                            out.value = SharedString::from("manual");
                        }
                    }
                    // A row that needs Zaparoo Pro or Warp stays usable:
                    // it carries the Pro badge, and Accept explains.
                    out.premium = branding_locked(ctx, id);
                    crate::device_setup::fill(ctx, id, None, &mut out);
                    if out.tone != crate::SetupTone::None {
                        m.setup_row_height()
                    } else if out.status_key == crate::ActionStatus::None {
                        m.row_height
                    } else {
                        m.row_height + m.action_band_height
                    }
                }
            };
            out.height = height as f32;
            offset += height;
            out
        })
        .collect()
}

/// The root category grid at this scene (`zaparoo_app::settings`).
fn root_geometry(ctx: &Ctx, app: &App) -> rules::RootGrid {
    rules::root_grid(
        &crate::router::output_scene(app).inputs(),
        lock(&ctx.shared).persist.settings.orientation != "horizontal",
        root_pages(ctx).len(),
    )
}

/// The band's scroll offset and painted height. The rule lives in
/// `zaparoo_app` so the snapshot tool solves it the same way rather than
/// keeping a second copy that can drift.
fn band_extent(rows: &[SettingsRow], index: usize, viewport: f32, lip: f32) -> (f32, f32) {
    let spans: Vec<(f32, f32)> = rows.iter().map(|r| (r.y_offset, r.height)).collect();
    rules::band_extent(&spans, index, viewport, lip)
}

/// Push the open page: its rows, the cursor, and (on the root) the
/// category tiles and their geometry.
pub fn render(ctx: &Ctx, app: &App) {
    let view = app.global::<SettingsView>();
    let page = view.get_page();
    let rows = rows(ctx, app, page);
    let index = (view.get_index().max(0) as usize).min(rows.len().saturating_sub(1));
    // Keep the focused row inside the viewport; the band never scrolls
    // past the last row.
    let geometry = page_geometry(app);
    let viewport = geometry.rows_viewport;
    let (scroll, shown) = band_extent(&rows, index, viewport as f32, geometry.pad as f32);
    // Rows before the cursor: the cursor's geometry is read out of the row
    // it points at, so an index that arrives ahead of a longer page reads
    // a row that is not there yet and collapses the fill for a frame.
    // Keyed, not replaced: a toggle flipping changes one row, and
    // resetting the list would rebuild the delegate that was mid-slide.
    crate::view_model::publish_keyed(
        &view.get_rows(),
        rows,
        PartialEq::eq,
        |old, new| old.id == new.id && old.kind == new.kind,
        |rows| view.set_rows(rows),
    );
    view.set_index(i32::try_from(index).unwrap_or(0));
    // Field position for the strip's cue: headings occupy row slots but
    // are never navigated to, so they must not inflate the denominator.
    {
        use slint::Model as _;
        let published = view.get_rows();
        let fields = |upto: usize| {
            (0..upto)
                .filter_map(|i| published.row_data(i))
                .filter(|row| {
                    row.kind == crate::RowKind::Field && row.control != crate::ControlKind::Info
                })
                .count()
        };
        view.set_field_index(i32::try_from(fields(index)).unwrap_or(0));
        view.set_field_count(i32::try_from(fields(published.row_count())).unwrap_or(0));
    }
    if page == crate::SettingsPage::Controllers {
        crate::controllers::publish(ctx, app, index);
    }
    push_page_geometry(&view, &geometry);
    view.set_rows_height(viewport as f32);
    view.set_rows_clip_height(shown);
    view.set_scroll(scroll);

    if page == crate::SettingsPage::Root {
        let cells: Vec<GridCell> = root_pages(ctx)
            .into_iter()
            .map(|p| GridCell {
                label_key: SharedString::from(p.id),
                glyph_key: SharedString::from(p.glyph),
                badge: if p.id == rules::DEVICE_SETUP_PAGE {
                    crate::device_setup::badge(ctx)
                } else {
                    0
                },
                ..Default::default()
            })
            .collect();
        let grid = root_geometry(ctx, app);
        crate::view_model::publish_cells(&view.get_cells(), cells, |rows| view.set_cells(rows));
        view.set_columns(grid.columns);
        view.set_rows_count(grid.rows);
        view.set_cell_width(grid.fit.cell_width as f32);
        view.set_cell_height(grid.fit.cell_height as f32);
        view.set_block_offset_x(grid.fit.block_offset_x as f32);
        view.set_block_offset_y(grid.fit.block_offset_y as f32);
        view.set_grid_y(grid.y as f32);
        view.set_grid_height(grid.height as f32);
    }
}

/// Re-push the open page after something it shows changed.
pub fn refresh(ctx: &Ctx, app: &App) {
    crate::first_start::refresh(ctx, app);
    if app.global::<crate::Shell>().get_active_screen() != crate::Screen::Settings {
        return;
    }
    render(ctx, app);
}

/// Open a page and seat the cursor.
pub fn open_page(ctx: &Ctx, app: &App, page: crate::SettingsPage) {
    let view = app.global::<SettingsView>();
    let old = view.get_page();
    if old != page {
        crate::core_settings::on_leave(ctx, old);
    }
    // Core's pages ask for what they show every time they open, so a
    // return from another screen never shows a stale answer.
    crate::core_settings::on_open(ctx, app, page);
    crate::device_setup::opened(ctx, app, page);
    view.set_page(page);
    let seat = rules::first_navigable(&rules::page_rows(page.token(), &inputs(ctx)));
    view.set_index(i32::try_from(seat).unwrap_or(0));
    render(ctx, app);
}

/// The page's rows changed under the cursor (Core answered after the page
/// opened): if it now sits on a row it cannot act on, move it to the first
/// one it can.
pub(crate) fn reseat(ctx: &Ctx, app: &App) {
    let (_, rows, index) = page_rows_now(ctx, app);
    if rows.get(index).is_some_and(|row| row.is_navigable()) {
        return;
    }
    let seat = rules::first_navigable(&rows);
    app.global::<SettingsView>()
        .set_index(i32::try_from(seat).unwrap_or(0));
}

pub(crate) fn capture_outgoing(app: &App) {
    let view = app.global::<SettingsView>();
    view.set_outgoing_page(view.get_page());
    view.set_outgoing_rows(view.get_rows());
    view.set_outgoing_index(view.get_index());
    view.set_outgoing_scroll(view.get_scroll());
    view.set_outgoing_rows_height(view.get_rows_height());
    view.set_outgoing_rows_clip_height(view.get_rows_clip_height());
}

/// A category is another level of Settings, not an in-place repaint.
pub(crate) fn navigate_page(ctx: &Ctx, app: &App, page: crate::SettingsPage) {
    let view = app.global::<SettingsView>();
    if view.get_page() == page {
        return;
    }
    if rules::gated_page(page.token())
        && !crate::core_settings::admitted(ctx, app, move |ctx, app| navigate_page(ctx, app, page))
    {
        return;
    }
    let from = view.get_page();
    // Account, Warp and the consent settings are Core's: ask when the page
    // opens, so it never shows a stale or never-fetched answer.
    if page == crate::SettingsPage::Online {
        crate::online::refresh(ctx, app);
    }
    // The RetroAchievements files can change behind the frontend's back
    // (Update All, a hand edit, a Core profile switch).
    if page == crate::SettingsPage::RetroAchievements {
        crate::retro_achievements::refresh(ctx, app);
    }
    let direction = if page == crate::SettingsPage::Root {
        -1
    } else {
        1
    };
    capture_outgoing(app);
    let ctx = ctx.clone();
    crate::router::transition_settings_page(app, direction, move |app| {
        open_page(&ctx, app, page);
        if page == crate::SettingsPage::Root {
            let index = root_pages(&ctx)
                .iter()
                .position(|page| page.id == from.token())
                .unwrap_or(0);
            app.global::<SettingsView>()
                .set_index(i32::try_from(index).unwrap_or(0));
        }
    });
}

/// A Settings page pinned to the Hub: straight to the page, and Back
/// returns to the Hub rather than to the root grid.
pub(crate) fn enter_page_from_hub(ctx: &Ctx, app: &App, page: crate::SettingsPage) {
    if !crate::kiosk::allows(ctx, zaparoo_app::kiosk::Area::Settings) {
        return;
    }
    if rules::gated_page(page.token())
        && !crate::core_settings::admitted(ctx, app, move |ctx, app| {
            enter_page_from_hub(ctx, app, page);
        })
    {
        return;
    }
    {
        let mut shared = lock(&ctx.shared);
        shared.persist.active_screen = "settings".to_string();
        shared.settings_from_hub = Some(page);
        shared.settings_focus = None;
        shared.first_start.away = false;
    }
    crate::router::save_persist(&ctx.shared);
    if page == crate::SettingsPage::Online {
        crate::online::refresh(ctx, app);
    }
    if page == crate::SettingsPage::RetroAchievements {
        crate::retro_achievements::refresh(ctx, app);
    }
    open_page(ctx, app, page);
    remember_focus(ctx, app);
    crate::router::transition_to_screen(app, crate::Screen::Settings, 1);
}

pub fn enter(ctx: &Ctx, app: &App, entry: EntryMode) {
    if !crate::kiosk::allows(ctx, zaparoo_app::kiosk::Area::Settings) {
        return;
    }
    let focus = {
        let mut shared = lock(&ctx.shared);
        shared.persist.active_screen = "settings".to_string();
        shared.settings_from_hub = None;
        if entry == EntryMode::Fresh {
            shared.settings_focus = None;
        }
        shared.settings_focus
    };
    let focus = match (focus, entry) {
        (None, EntryMode::Restore) => restored_focus(ctx),
        (focus, _) => focus,
    };
    crate::router::save_persist(&ctx.shared);
    match focus {
        Some((page, index)) => {
            open_page(ctx, app, page);
            let rows = rules::page_rows(page.token(), &inputs(ctx));
            let seat = rules::restore_seat(&rows, index);
            app.global::<SettingsView>()
                .set_index(i32::try_from(seat).unwrap_or(0));
            render(ctx, app);
        }
        None => open_page(ctx, app, crate::SettingsPage::Root),
    }
    remember_focus(ctx, app);
    crate::router::transition_to_screen(app, crate::Screen::Settings, 1);
}

/// Back out of the About screen onto the page that opened it.
pub fn return_from_about(ctx: &Ctx, app: &App) {
    lock(&ctx.shared).persist.active_screen = "settings".to_string();
    crate::router::save_persist(&ctx.shared);
    show_about_return(ctx, app);
}

/// Back onto a page from a screen one of its rows opened, seated on `row`
/// as the page stands now (Log in becomes Log out once a login is saved).
pub(crate) fn show_return(ctx: &Ctx, app: &App, page: crate::SettingsPage, row: &str) {
    open_page(ctx, app, page);
    let rows = rules::page_rows(page.token(), &inputs(ctx));
    app.global::<SettingsView>()
        .set_index(i32::try_from(rules::seat_of(&rows, row)).unwrap_or(0));
    render(ctx, app);
    remember_focus(ctx, app);
    crate::router::transition_to_screen(app, crate::Screen::Settings, -1);
}

/// Apply a change to what the open page shows that can add or drop rows
/// around the cursor (Core's backup report arriving), keeping the cursor
/// on the row it was on.
pub(crate) fn keep_seat(ctx: &Ctx, app: &App, change: impl FnOnce()) {
    let (_, before, index) = page_rows_now(ctx, app);
    let id = before
        .get(index)
        .filter(|row| row.is_navigable())
        .map(|row| row.id());
    change();
    let (_, rows, _) = page_rows_now(ctx, app);
    let seat = id.map_or_else(
        || rules::first_navigable(&rows),
        |id| rules::seat_of(&rows, id),
    );
    app.global::<SettingsView>()
        .set_index(i32::try_from(seat).unwrap_or(0));
}

/// Put the cursor on `row` of the open page, after the row it was on has
/// gone (Log out becomes Log in).
pub(crate) fn reseat_to(ctx: &Ctx, app: &App, row: &str) {
    let (_, rows, _) = page_rows_now(ctx, app);
    app.global::<SettingsView>()
        .set_index(i32::try_from(rules::seat_of(&rows, row)).unwrap_or(0));
    refresh(ctx, app);
    remember_focus(ctx, app);
}

/// Step back to `page` from a page inside it, seated on `row`.
pub(crate) fn return_to_row(ctx: &Ctx, app: &App, page: crate::SettingsPage, row: &'static str) {
    capture_outgoing(app);
    let ctx = ctx.clone();
    crate::router::transition_settings_page(app, -1, move |app| {
        open_page(&ctx, app, page);
        let rows = rules::page_rows(page.token(), &inputs(&ctx));
        app.global::<SettingsView>()
            .set_index(i32::try_from(rules::seat_of(&rows, row)).unwrap_or(0));
        render(&ctx, app);
        remember_focus(&ctx, app);
    });
}

/// Something a page lists live changed (a controller connected, a device
/// was found): apply it, and keep the cursor on the row it was on even
/// as entries come and go around it.
pub(crate) fn live_update(
    ctx: &Ctx,
    app: &App,
    apply: impl FnOnce(&mut crate::controllers::Model),
) {
    let on_screen = app.global::<crate::Shell>().get_active_screen() == crate::Screen::Settings;
    if !on_screen {
        apply(&mut lock(&ctx.shared).controllers);
        return;
    }
    let (_, rows, index) = page_rows_now(ctx, app);
    let focused = rows
        .get(index)
        .map(|row| lock(&ctx.shared).controllers.row_key(*row));
    apply(&mut lock(&ctx.shared).controllers);
    let (page, rows, index) = page_rows_now(ctx, app);
    if page != crate::SettingsPage::Root {
        if let Some(focused) = focused {
            let keys: Vec<String> = {
                let shared = lock(&ctx.shared);
                rows.iter()
                    .map(|row| shared.controllers.row_key(*row))
                    .collect()
            };
            let seat = rules::follow_seat(&rows, |i| keys[i].clone(), &focused, index);
            app.global::<SettingsView>()
                .set_index(i32::try_from(seat).unwrap_or(0));
        }
    }
    render(ctx, app);
    remember_focus(ctx, app);
}

pub(crate) fn show_about_return(ctx: &Ctx, app: &App) {
    // Stage the actual destination before arming the route, not a temporary root grid.
    let index = lock(&ctx.shared)
        .settings_focus
        .filter(|(page, _)| *page == crate::SettingsPage::About)
        .map_or(0, |(_, index)| index);
    open_page(ctx, app, crate::SettingsPage::About);
    let rows = rules::page_rows(crate::SettingsPage::About.token(), &inputs(ctx));
    app.global::<SettingsView>()
        .set_index(i32::try_from(rules::restore_seat(&rows, index)).unwrap_or(0));
    render(ctx, app);
    crate::router::transition_to_screen(app, crate::Screen::Settings, -1);
}

// ---------- Input ----------

fn page_rows_now(ctx: &Ctx, app: &App) -> (crate::SettingsPage, Vec<Row>, usize) {
    let view = app.global::<SettingsView>();
    let page = view.get_page();
    let rows = rules::page_rows(page.token(), &inputs(ctx));
    let index = (view.get_index().max(0) as usize).min(rows.len().saturating_sub(1));
    (page, rows, index)
}

pub fn handle_action(ctx: &Ctx, app: &App, action: &str) {
    dispatch(ctx, app, action);
    remember_focus(ctx, app);
}

/// Keep the page and row for Back and in-process restoration.
fn remember_focus(ctx: &Ctx, app: &App) {
    let view = app.global::<SettingsView>();
    let mut page = view.get_page();
    let mut index = usize::try_from(view.get_index()).unwrap_or(0);
    // The Controllers pages are never come back to: their search is over
    // by then. Coming back lands on the row that opens them.
    if matches!(
        page,
        crate::SettingsPage::Controllers | crate::SettingsPage::PairedControllers
    ) {
        page = crate::SettingsPage::Controls;
        index = rules::seat_of(&rules::page_rows(page.token(), &inputs(ctx)), "controllers");
    }
    lock(&ctx.shared).settings_focus = Some((page, index));
    keep_page(ctx, page, index);
}

/// The Readers, Profiles or System row a kill returns to, for the page
/// now showing: its own row there, or the row that opens it on the kept
/// page above it. Anywhere else, Settings comes back at its root.
fn kept_position(ctx: &Ctx, page: crate::SettingsPage, index: usize) -> persist::SettingsPageState {
    let mut page = page;
    let mut row = rules::page_rows(page.token(), &inputs(ctx))
        .get(index)
        .map(|row| row.id().to_string())
        .unwrap_or_default();
    loop {
        if rules::kept_page(page.token()) {
            return persist::SettingsPageState {
                page: page.token().to_string(),
                row,
            };
        }
        let Some((parent, opener)) = crate::core_settings::parent(page) else {
            return persist::SettingsPageState::default();
        };
        page = parent;
        row = opener.to_string();
    }
}

/// Write the kept position once the cursor rests, as the browse lists do.
fn keep_page(ctx: &Ctx, page: crate::SettingsPage, index: usize) {
    let kept = kept_position(ctx, page, index);
    let seq = {
        let mut shared = lock(&ctx.shared);
        if shared.persist.settings_page == kept {
            return;
        }
        shared.persist.settings_page = kept;
        shared.settings_persist_seq += 1;
        shared.settings_persist_seq
    };
    let ctx = ctx.clone();
    slint::Timer::single_shot(
        std::time::Duration::from_millis(zaparoo_app::media_list::PERSIST_DEBOUNCE_MS),
        move || {
            if lock(&ctx.shared).settings_persist_seq == seq {
                crate::router::save_persist(&ctx.shared);
            }
        },
    );
}

/// A cold start's Settings focus: the kept page and row, if one was saved.
fn restored_focus(ctx: &Ctx) -> Option<(crate::SettingsPage, usize)> {
    let kept = lock(&ctx.shared).persist.settings_page.clone();
    let page = crate::SettingsPage::try_from(kept.page.as_str()).ok()?;
    if !rules::kept_page(page.token()) {
        return None;
    }
    let rows = rules::page_rows(page.token(), &inputs(ctx));
    Some((page, rules::seat_of(&rows, &kept.row)))
}

#[allow(
    clippy::too_many_lines,
    reason = "the Settings input ladder, one arm per action"
)]
fn dispatch(ctx: &Ctx, app: &App, action: &str) {
    let (page, rows, index) = page_rows_now(ctx, app);
    let view = app.global::<SettingsView>();

    if page == crate::SettingsPage::Root {
        match action {
            actions::LEFT | actions::RIGHT | actions::UP | actions::DOWN => {
                let (dx, dy) = match action {
                    actions::LEFT => (-1, 0),
                    actions::RIGHT => (1, 0),
                    actions::UP => (0, -1),
                    _ => (0, 1),
                };
                let columns = view.get_columns().max(1) as usize;
                let next = rules::root_grid_move(index, rows.len(), columns, dx, dy);
                view.set_index(i32::try_from(next).unwrap_or(0));
            }
            actions::ACCEPT => {
                if let Some(row) = rows.get(index) {
                    if row.id() == rules::MUSIC_PAGE {
                        crate::music::enter(ctx, app, crate::music::Origin::Settings);
                    } else if let Ok(page) = crate::SettingsPage::try_from(row.id()) {
                        navigate_page(ctx, app, page);
                    }
                }
            }
            actions::CANCEL => {
                lock(&ctx.shared).persist.active_screen = "hub".to_string();
                crate::router::save_persist(&ctx.shared);
                leave_settings(ctx);
                crate::router::return_to_hub(ctx, app);
            }
            actions::CONTEXT_MENU => {
                if let Some(row) = rows.get(index) {
                    open_tile_options(ctx, app, row.id());
                }
            }
            _ => {}
        }
        return;
    }

    match action {
        actions::UP => {
            let next = rules::seek_navigable(&rows, index, -1);
            view.set_index(i32::try_from(next).unwrap_or(0));
            render(ctx, app);
        }
        actions::DOWN => {
            let next = rules::seek_navigable(&rows, index, 1);
            view.set_index(i32::try_from(next).unwrap_or(0));
            render(ctx, app);
        }
        // Left and Right flip a toggle in place and step a slider; pickers
        // open their list, so a long option list never has to be cycled
        // blind.
        actions::LEFT | actions::RIGHT => {
            if let Some(Row::Item {
                id,
                index,
                control: Control::Toggle,
            }) = rows.get(index)
            {
                crate::core_settings::toggle_item(ctx, app, id, *index);
                return;
            }
            if let Some(Row::Field { id, control }) = rows.get(index) {
                if blocked(ctx, id) {
                    return;
                }
                match control {
                    Control::Toggle => {
                        let id = *id;
                        if gate_row(ctx, app, id, move |ctx, app| toggle(ctx, app, id)) {
                            toggle(ctx, app, id);
                        }
                    }
                    Control::Slider => {
                        step_slider(ctx, app, id, if action == actions::LEFT { -1 } else { 1 });
                    }
                    _ => {}
                }
            }
        }
        actions::ACCEPT => match rows.get(index) {
            Some(Row::Field { id, control }) => accept(ctx, app, id, *control),
            Some(Row::Item {
                id: "foundDevice",
                index,
                ..
            }) => crate::controllers::accept_device(ctx, app, *index),
            Some(Row::Item { id, index, .. }) => {
                let (id, index) = (*id, *index);
                let retry = move |ctx: &Ctx, app: &App| {
                    crate::core_settings::accept_item(ctx, app, id, index);
                };
                if gate_row(ctx, app, id, retry) {
                    crate::core_settings::accept_item(ctx, app, id, index);
                }
            }
            _ => {}
        },
        actions::CONTEXT_MENU => match rows.get(index) {
            Some(Row::Item {
                id: "pairedDevice",
                index,
                ..
            }) => crate::controllers::open_options(ctx, app, *index),
            Some(Row::Item { id, index, .. }) if crate::core_settings::has_options(id) => {
                crate::core_settings::options_item(ctx, app, id, *index);
            }
            _ => {}
        },
        actions::CANCEL => back(ctx, app, page),
        _ => {}
    }
}

/// Cancel on a page below the root: a nested page returns to the row that
/// opened it, a top-level page to the root (or the Hub it was opened from).
fn back(ctx: &Ctx, app: &App, page: crate::SettingsPage) {
    match page {
        crate::SettingsPage::Screensaver => {
            return_to_row(ctx, app, crate::SettingsPage::Appearance, "screensaver");
        }
        crate::SettingsPage::Controllers => crate::controllers::leave_controllers(ctx, app),
        crate::SettingsPage::PairedControllers => crate::controllers::leave_paired(ctx, app),
        page if crate::core_settings::parent(page).is_some() && !from_hub_page(ctx, page) => {
            let Some((parent, row)) = crate::core_settings::parent(page) else {
                return;
            };
            let item = crate::core_settings::parent_item(ctx, page);
            return_to_item(ctx, app, parent, row, item);
        }
        _ => {
            let from_hub = lock(&ctx.shared).settings_from_hub.take().is_some();
            if from_hub {
                lock(&ctx.shared).persist.active_screen = "hub".to_string();
                crate::router::save_persist(&ctx.shared);
                leave_settings(ctx);
                if crate::first_start::returned(ctx, app) {
                    return;
                }
                crate::router::return_to_hub(ctx, app);
            } else {
                navigate_page(ctx, app, crate::SettingsPage::Root);
            }
        }
    }
}

/// A page pinned to the Hub that is also nested (Language under System):
/// Back from it returns to the Hub it was opened from.
fn from_hub_page(ctx: &Ctx, page: crate::SettingsPage) -> bool {
    lock(&ctx.shared).settings_from_hub == Some(page)
}

/// Settings went away: the admin gate locks again, and a token inspector
/// lets `ZapScript` run.
pub(crate) fn leave_settings(ctx: &Ctx) {
    crate::token_inspector::close(ctx);
    crate::core_settings::left_settings(ctx);
}

/// A row only an admin may act on: true when the action may run now.
/// Otherwise the PIN panel opens and `retry` runs once it is unlocked.
fn gate_row(ctx: &Ctx, app: &App, id: &str, retry: impl FnOnce(&Ctx, &App) + 'static) -> bool {
    !rules::gated_row(id) || crate::core_settings::admitted(ctx, app, retry)
}

/// Step back to `page`, seated on `row`, or on its `item`th entry when the
/// row is one entry of a list.
fn return_to_item(
    ctx: &Ctx,
    app: &App,
    page: crate::SettingsPage,
    row: &'static str,
    item: Option<usize>,
) {
    capture_outgoing(app);
    let ctx = ctx.clone();
    crate::router::transition_settings_page(app, -1, move |app| {
        open_page(&ctx, app, page);
        let rows = rules::page_rows(page.token(), &inputs(&ctx));
        let seat = item
            .and_then(|item| {
                rows.iter().position(
                    |r| matches!(r, Row::Item { id, index, .. } if *id == row && *index == item),
                )
            })
            .unwrap_or_else(|| rules::seat_of(&rows, row));
        app.global::<SettingsView>()
            .set_index(i32::try_from(seat).unwrap_or(0));
        render(&ctx, app);
        remember_focus(&ctx, app);
    });
}

/// Options on a root tile: pin it to the Hub, or take it off.
fn open_tile_options(ctx: &Ctx, app: &App, id: &str) {
    let pinned = crate::hub::has_setting(&lock(&ctx.shared), id);
    let row = if pinned {
        crate::router::menu_row_keyed("hub_toggle", "hub:remove", "")
    } else {
        crate::router::menu_row_keyed("hub_toggle", "add_to_hub", "")
    };
    crate::router::present_list(
        ctx,
        app,
        ListContext::SettingsTileOptions(id.to_string()),
        "title:options",
        vec![row],
    );
}

/// A row that cannot be used right now: drawn muted, and no input changes
/// it. Every way of acting on a row (Accept, Left/Right on a toggle, the
/// pointer) asks this first, so none of them can act on a row the page
/// shows as unavailable.
fn blocked(ctx: &Ctx, id: &str) -> bool {
    let online_linked = lock(&ctx.shared).online.linked;
    waits(id, &inputs(ctx), online_linked) || crate::core_settings::refused(&lock(&ctx.shared), id)
}

#[allow(
    clippy::too_many_lines,
    reason = "one arm per kind of Settings control"
)]
fn accept(ctx: &Ctx, app: &App, id: &str, control: Control) {
    if blocked(ctx, id) {
        return;
    }
    let retry = {
        let id = id.to_string();
        move |ctx: &Ctx, app: &App| accept(ctx, app, &id, control)
    };
    if !gate_row(ctx, app, id, retry) {
        return;
    }
    // A row that opens a page of its own (Language and region under
    // System, the Readers pages).
    // With no folder to list, the page of folders has only one thing to do.
    if id == rules::SETUP_FOLDERS_PAGE && ctx.folders.known_empty() {
        accept(ctx, app, "addGameFolder", Control::Action);
        return;
    }
    if control == Control::Navigate {
        let page = crate::SettingsPage::try_from(id).ok().or_else(|| {
            zaparoo_app::readers::opens(id)
                .and_then(|token| crate::SettingsPage::try_from(token).ok())
        });
        if let Some(page) = page {
            navigate_page(ctx, app, page);
            return;
        }
    }
    if branding_locked(ctx, id) {
        let linked = lock(&ctx.shared).online.linked;
        crate::router::open_logo_support(app, linked);
        return;
    }
    let ms = crate::router::media_state(ctx);
    match control {
        Control::Toggle => toggle(ctx, app, id),
        Control::TriToggle => crate::online::toggle_all_features(ctx, app),
        Control::Picker => open_picker(ctx, app, id),
        Control::Info | Control::Notice | Control::Slider | Control::Device => {}
        Control::Navigate | Control::Action => match id {
            "backgroundImage" => crate::file_browser::open_background(ctx, app),
            "headerLogoImage" => crate::file_browser::open_header_logo(ctx, app),
            "aboutLicense" => crate::router::enter_about(ctx, app, EntryMode::Fresh),
            "credits" => crate::credits::enter(ctx, app, EntryMode::Fresh),
            "documentation" => crate::router::open_documentation_qr(app),
            "uploadLog" => crate::log_upload::open(ctx, app),
            "pairDevice" => {
                crate::pairing::open(ctx, app);
            }
            "addGameFolder" => crate::device_setup::explain_folder(app),
            "setupArt" => crate::device_setup::accept(ctx, app, id),
            "detectLaunchers" => crate::launcher_scan::request(ctx, app),
            "playtimeAccess" => crate::playtime_access::request(ctx, app),
            "onlineLinkAccount" | "onlineUnlinkAccount" => {
                crate::online::accept_account(ctx, app);
            }
            "onlineManageBackups" => crate::online_list::open_backups(ctx, app),
            "onlineLocalBackups" => crate::online_list::open_local(ctx, app),
            "onlineRemoteActivity" => crate::online_list::open_activity(ctx, app),
            "crtCalibration" => crate::router::open_crt_calibration(ctx, app),
            "launcherPreference" => crate::launcher_prefs::open(ctx, app),
            "controllers" => crate::controllers::open_controllers(ctx, app),
            "screensaver" => navigate_page(ctx, app, crate::SettingsPage::Screensaver),
            "pairedControllers" => crate::controllers::open_paired(ctx, app),
            "raLogIn" => crate::ra_login::open(ctx, app),
            "raLogOut" => crate::router::confirm_ra_log_out(app),
            "updateMediaDb" => {
                if ms.indexing || ms.optimizing {
                    let client = ctx.store.client();
                    let ctx2 = ctx.clone();
                    let weak = app.as_weak();
                    let wait = crate::cue::begin(ctx, app, crate::AppCue::Cancelling, "", "");
                    ctx.handle.spawn(async move {
                        let result = client.media_generate_cancel().await;
                        let _ = weak.upgrade_in_event_loop(move |app| {
                            crate::cue::end(&ctx2, &app, wait);
                            if let Err(e) = result {
                                tracing::warn!("cancel index failed: {}", e.message);
                                crate::router::report_action_error(&ctx2, &app, "media_cancel", "");
                            }
                        });
                    });
                } else {
                    crate::media_setup::open(
                        ctx,
                        app,
                        zaparoo_app::media_setup::Kind::Index,
                        zaparoo_app::media_setup::Scope::All,
                    );
                }
            }
            "runScraper" => {
                if ms.scraping {
                    let client = ctx.store.client();
                    let ctx2 = ctx.clone();
                    let weak = app.as_weak();
                    let wait = crate::cue::begin(ctx, app, crate::AppCue::Cancelling, "", "");
                    ctx.handle.spawn(async move {
                        let result = client.media_scrape_cancel().await;
                        let _ = weak.upgrade_in_event_loop(move |app| {
                            crate::cue::end(&ctx2, &app, wait);
                            if let Err(e) = result {
                                tracing::warn!("cancel scrape failed: {}", e.message);
                                crate::router::report_action_error(&ctx2, &app, "media_cancel", "");
                            }
                        });
                    });
                } else {
                    crate::cover_sources::open(ctx, app, zaparoo_app::media_setup::Scope::All);
                }
            }
            _ => {
                crate::core_settings::accept(ctx, app, id);
            }
        },
    }
}

/// Invert a persisted switch and return its new value.
fn flip(value: &mut bool) -> bool {
    *value = !*value;
    *value
}

/// Flip a toggle and apply it. The CRT switch restarts instead.
/// The Reduce motion toggle: the shell's flag, the
/// background crossfade and the motion switch for the current output.
fn apply_reduce_motion(ctx: &Ctx, app: &App, value: bool) {
    app.global::<crate::Shell>().set_reduce_motion(value);
    crate::background::set_crossfade(crate::display::background_crossfade(ctx.is_mister, value));
    let scene = crate::router::output_scene(app);
    app.global::<crate::Motion>()
        .set_enabled(crate::display::motion_enabled(
            value,
            ctx.is_mister,
            scene.crt,
            scene.inputs().resolution_height().max(0) as u32,
        ));
}

fn toggle(ctx: &Ctx, app: &App, id: &str) {
    if id == "crtEnabled" {
        crate::router::stage_restart(ctx, app, PendingRestart::CrtEnabled(!ctx.crt_enabled));
        return;
    }
    if id == "hdCrt" {
        let on = crate::display_revert::host().hd_crt_on;
        crate::router::stage_restart(ctx, app, PendingRestart::HdCrt(!on));
        return;
    }
    // Core owns every Online consent setting; nothing is saved locally.
    if let Some(feature) = crate::online::Feature::from_id(id) {
        crate::online::toggle_feature(ctx, app, feature);
        return;
    }
    if id == "onlineAutoBackup" {
        crate::online::toggle_auto_backup(ctx, app);
        return;
    }
    // Core owns the launcher preference; MiSTer_RA's cfg holds the rest.
    if id == "raLaunchers" {
        crate::launcher_prefs::set_retro_achievements(ctx, app, !checked(ctx, id));
        return;
    }
    if !zaparoo_app::retro_achievements::option_edits(id, true).is_empty() {
        crate::retro_achievements::toggle_option(ctx, app, id);
        return;
    }
    // The device's own switches: its settings turn them, and it says so after.
    if matches!(id, "setupPlaytime" | "setupHome") {
        crate::device_setup::accept(ctx, app, id);
        return;
    }
    if crate::core_settings::toggle(ctx, app, id) {
        return;
    }
    let debug_on = checked(ctx, "debugLogging");
    if id == "debugLogging" {
        crate::core_settings::set_debug_logging(ctx, app, !debug_on);
    }
    let value = {
        let mut shared = lock(&ctx.shared);
        if id == "showHidden" {
            shared.show_hidden = !shared.show_hidden;
            shared.persist.settings.show_hidden = shared.show_hidden;
            shared.show_hidden
        } else {
            let s = &mut shared.persist.settings;
            match id {
                "showOriginalFilenames" => flip(&mut s.show_original_filenames),
                "showTags" => flip(&mut s.show_tags),
                "verticalGamesOnly" => flip(&mut s.vertical_games_only),
                "misterNames" => flip(&mut s.mister_names),
                "reduceMotion" => flip(&mut s.reduce_motion),
                "screenReader" => flip(&mut s.screen_reader),
                "chooseProfileAtStartup" => flip(&mut s.choose_profile_at_startup),
                "showMenuRow" => flip(&mut s.show_menu_row),
                "showHelpBar" => flip(&mut s.show_help_bar),
                "mouseEnabled" => flip(&mut s.mouse_enabled),
                "swapConfirmCancel" => flip(&mut s.swap_confirm_cancel),
                "swapOptionsView" => flip(&mut s.swap_options_view),
                // One row for the frontend's flag and Core's: a mixed
                // state reads Off, and choosing it turns both on.
                "debugLogging" => {
                    s.debug_logging = !debug_on;
                    s.debug_logging
                }
                _ => return,
            }
        }
    };
    save(ctx, app);
    match id {
        "showHidden" => {
            crate::router::reproject_hub(ctx, app);
            crate::systems::reproject(ctx, app);
            crate::games::refresh_visibility(ctx, app);
        }
        "showOriginalFilenames" | "showTags" => crate::games::reproject(ctx, app),
        "verticalGamesOnly" => crate::tate::changed(ctx, app),
        "misterNames" => {
            if value {
                crate::systems::load_mister_names(&mut lock(&ctx.shared));
            }
            crate::systems::reproject(ctx, app);
            crate::router::reproject_hub(ctx, app);
        }
        "reduceMotion" => apply_reduce_motion(ctx, app, value),
        "screenReader" => crate::speech::switched(ctx, app, value),
        "mouseEnabled" => app.global::<crate::Shell>().set_mouse_enabled(value),
        "showMenuRow" => {
            // The row's band is in the sizing table and every screen's
            // geometry: the same push a help bar wrap uses.
            app.global::<crate::Sizing>().set_menu_row_enabled(value);
            crate::sizing::apply_scene(app, crate::router::output_scene(app));
            crate::router::relayout(ctx, app);
        }
        "showHelpBar" => {
            // Same push: the bar's height is in the sizing table.
            app.global::<crate::Sizing>().set_help_bar_enabled(value);
            crate::sizing::apply_scene(app, crate::router::output_scene(app));
            crate::router::relayout(ctx, app);
        }
        "swapConfirmCancel" | "swapOptionsView" => crate::apply_buttons(ctx, app),
        _ => {}
    }
    refresh(ctx, app);
}

/// Open a picker over the row's options, focused on the current value.
pub(crate) fn open_picker(ctx: &Ctx, app: &App, id: &str) {
    let values = options(ctx, id);
    if values.is_empty() {
        return;
    }
    let current = current_value(ctx, id);
    let initial = values.iter().position(|v| *v == current).unwrap_or(0);
    // The view translates the value; the picker rows carry the id so it
    // can, through the same vocabulary the field uses.
    let entries: Vec<crate::MenuEntry> = values
        .iter()
        .map(|value| crate::MenuEntry {
            role: crate::MenuRole::default(),
            detail_key: SharedString::default(),
            id: SharedString::from(value.as_str()),
            // A user color scheme is named as written; every other value
            // is translated by the view.
            label: SharedString::from(
                (id == "colorScheme")
                    .then(|| zaparoo_app::palette::custom_name(value))
                    .flatten()
                    .unwrap_or_default(),
            ),
            label_key: SharedString::default(),
            enabled: true,
            reason_key: SharedString::default(),
            detail: SharedString::default(),
        })
        .collect();
    // Extra time is added on top of what was granted: no choice is the
    // current one.
    let entries = if id == zaparoo_app::playtime::EXTRA_TIME_ROW {
        entries
    } else {
        crate::router::mark_chosen(entries, initial)
    };
    lock(&ctx.shared).list_context = ListContext::SettingsPicker(id.to_string());
    let overlays = app.global::<crate::Overlays>();
    // The view translates both the title and every row through the
    // settings vocabulary.
    overlays.set_list_setting_id(SharedString::from(id));
    overlays.set_list_title(SharedString::default());
    overlays.set_list_form(false);
    overlays.set_list_entries(ModelRc::new(VecModel::from(entries)));
    overlays.set_list_index(i32::try_from(initial).unwrap_or(0));
    overlays.set_list_open(true);
}

/// Open a picker over entries a Core page built itself (a reader type's
/// modes), focused on `current`. The view names every entry through the
/// settings vocabulary under `id`, like any other picker.
pub(crate) fn present_picker(
    ctx: &Ctx,
    app: &App,
    id: &str,
    entries: Vec<crate::MenuEntry>,
    current: usize,
) {
    if entries.is_empty() {
        return;
    }
    let entries = crate::router::mark_chosen(entries, current);
    lock(&ctx.shared).list_context = ListContext::SettingsPicker(id.to_string());
    let overlays = app.global::<crate::Overlays>();
    overlays.set_list_setting_id(SharedString::from(id));
    overlays.set_list_title(SharedString::default());
    overlays.set_list_form(false);
    overlays.set_list_entries(ModelRc::new(VecModel::from(entries)));
    overlays.set_list_index(i32::try_from(current).unwrap_or(0));
    overlays.set_list_open(true);
}

/// A picker row was accepted: stage the restart-applied ones, apply the
/// rest at once.
pub fn picker_selected(ctx: &Ctx, app: &App, id: &str, value: &str) {
    if id == "language" {
        crate::speech::before_language(ctx, app, value);
    }
    if crate::core_settings::picker_selected(ctx, app, id, value) {
        return;
    }
    if id == "resolution" {
        if value != lock(&ctx.shared).persist.settings.resolution {
            crate::router::stage_restart(ctx, app, PendingRestart::Resolution(value.to_string()));
        }
        return;
    }
    if id == "crtVideoStandard" {
        if value != lock(&ctx.shared).persist.settings.crt_video_standard {
            crate::router::stage_restart(ctx, app, PendingRestart::CrtStandard(value.to_string()));
        }
        return;
    }
    if id == "crtAspect" {
        if value != lock(&ctx.shared).persist.settings.crt_aspect {
            crate::router::stage_restart(ctx, app, PendingRestart::CrtAspect(value.to_string()));
        }
        return;
    }
    if id == "onlineBackupSchedule" {
        crate::online::set_backup_schedule(ctx, app, value);
        return;
    }
    if id == "raPopupPosition" {
        crate::retro_achievements::set_popup_position(ctx, app, value);
        return;
    }
    if id == "backgroundSource" {
        pick_background_source(ctx, app, value);
        return;
    }
    {
        let mut shared = lock(&ctx.shared);
        let s = &mut shared.persist.settings;
        match id {
            "orientation" => s.orientation = value.to_string(),
            "interfaceProfile" => s.interface_profile = value.to_string(),
            "screensaverTimeout" => s.screensaver_timeout = value.to_string(),
            "screensaverStyle" => s.screensaver_style = value.to_string(),
            "screensaverBouncing" => s.screensaver_bouncing = value.to_string(),
            "screensaverGames" => s.screensaver_games = value.to_string(),
            "screensaverArtwork" => s.screensaver_artwork = value.to_string(),
            "systemsLayout" => s.systems_browse_layout = value.to_string(),
            "gamesLayout" => s.games_browse_layout = value.to_string(),
            "systemLogoStyle" => s.system_logo_style = value.to_string(),
            "colorScheme" => s.color_scheme = value.to_string(),
            "colorIntensity" => s.color_intensity = value.to_string(),
            "menuSounds" => s.menu_sounds = value.to_string(),
            "speechSpeed" => s.speech_speed = value.to_string(),
            "speechPitch" => s.speech_pitch = value.to_string(),
            "speechVolume" => s.speech_volume = value.to_string(),
            "speechDetail" => s.speech_detail = value.to_string(),
            "mediaImageType" => s.media_image_type = value.to_string(),
            "listLeftRight" => s.list_left_right = value.to_string(),
            "detailPaneSide" => s.detail_pane_side = value.to_string(),
            "detailPaneSidePortrait" => s.detail_pane_side_portrait = value.to_string(),
            "hubTileSize" => s.hub_tile_size = value.to_string(),
            "gridTileSize" => s.grid_tile_size = value.to_string(),
            "startScreen" => s.start_screen = value.to_string(),
            "language" => {
                s.language = value.to_string();
                crate::apply_language(value);
                crate::showcase::set_language(value);
                crate::status::set_language(&ctx.status, &crate::effective_language(value));
            }
            "region" => s.region = value.to_string(),
            "clockFormat" => s.clock_format = value.to_string(),
            "buttonLayout" => s.button_layout = value.to_string(),
            "gameBackground" => s.game_background = value.to_string(),
            "backgroundListStyle" => s.background_list_style = value.to_string(),
            "headerLogo" => {
                s.header_logo = value.to_string();
                // Hiding the logo stops it bouncing too: the clock takes
                // its place. Nothing else ties the two together.
                let bouncing = screensaver::after_header_logo(
                    Bouncing::parse(&s.screensaver_bouncing),
                    HeaderLogo::parse(value),
                );
                s.screensaver_bouncing = bouncing.token().to_string();
            }
            _ => return,
        }
    }
    save(ctx, app);
    apply(ctx, app, id, value);
    refresh(ctx, app);
}

/// Show the detail pane where the settings put it on the screen as it is
/// turned now.
fn push_detail_pane_side(ctx: &Ctx, app: &App) {
    let side = crate::games::detail_pane_side(&lock(&ctx.shared).persist.settings);
    app.global::<crate::Shell>()
        .set_detail_pane_side(crate::state_types::pane_side(side));
}

/// The live half of a picked value.
fn apply(ctx: &Ctx, app: &App, id: &str, value: &str) {
    match id {
        "orientation" => {
            let orientation =
                crate::Orientation::try_from(value).unwrap_or(crate::Orientation::Horizontal);
            app.global::<crate::Shell>().set_orientation(orientation);
            // Each orientation has its own side, read before the new scene
            // is laid out.
            push_detail_pane_side(ctx, app);
            app.global::<crate::Sizing>()
                .set_swap_axes(orientation != crate::Orientation::Horizontal);
            crate::set_live_orientation(app, orientation, ctx.framebuffer_size);
            crate::tate::changed(ctx, app);
        }
        "interfaceProfile" => {
            crate::apply_interface_profile(app, value);
            crate::sizing::apply_scene(app, crate::router::output_scene(app));
        }
        "language" => {
            crate::speech::apply(ctx, app);
            crate::router::apply_clock_setting(ctx, app);
        }
        "clockFormat" => crate::router::apply_clock_setting(ctx, app),
        "buttonLayout" => crate::apply_buttons(ctx, app),
        "systemLogoStyle" | "region" => {
            crate::systems::reproject(ctx, app);
            crate::router::reproject_hub(ctx, app);
        }
        "colorScheme" | "colorIntensity" => {
            let (scheme, intensity) = {
                let shared = lock(&ctx.shared);
                (
                    shared.persist.settings.color_scheme.clone(),
                    shared.persist.settings.color_intensity.clone(),
                )
            };
            // apply_palette re-tints the heart glyph itself; the logo
            // ramps follow from the new palette.
            let palette = crate::theme::apply_palette(app, &scheme, &intensity);
            let (rest, focus) = crate::theme::logo_tints(&palette);
            ctx.logos.set_tints(rest, focus);
            crate::systems::reproject(ctx, app);
            crate::router::reproject_hub(ctx, app);
            // The background dims toward the scheme's ground.
            crate::background::ground_changed(app);
        }
        "mediaImageType" => {
            // Every cached cover and every recorded cold-boot path is the
            // old type's; ask Core again as each one is shown.
            ctx.media.set_preferred_image_type(value);
            ctx.media.clear();
            crate::hub_covers::refresh_for_image_type(ctx);
            crate::router::reproject_hub(ctx, app);
            crate::games::reproject(ctx, app);
        }
        // Heard at once, so the level can be judged without leaving.
        "menuSounds" => ctx.sounds.set_level(Level::parse(value)),
        "screensaverTimeout" => crate::router::reset_idle(ctx, app),
        "startScreen" => crate::start_screen::changed(ctx, app),
        // The Bouncing, Games and Artwork rows come and go with the style,
        // and Games with what bounces.
        "screensaverStyle" | "screensaverBouncing" => reseat_to(ctx, app, id),
        "gameBackground" | "backgroundListStyle" => {
            apply_background(ctx);
            // The rows that only shape an image come and go with it.
            reseat_to(ctx, app, id);
        }
        "listLeftRight" => crate::games::reproject(ctx, app),
        "hubTileSize" => {
            // Same push as the Menu row: the page shape is in the sizing
            // table.
            app.global::<crate::Sizing>()
                .set_hub_tile_size(crate::state_types::tile_size(value));
            crate::sizing::apply_scene(app, crate::router::output_scene(app));
            crate::router::relayout(ctx, app);
        }
        "gridTileSize" => {
            app.global::<crate::Sizing>()
                .set_grid_tile_size(crate::state_types::tile_size(value));
            crate::sizing::apply_scene(app, crate::router::output_scene(app));
            crate::router::relayout(ctx, app);
        }
        "detailPaneSide" => push_detail_pane_side(ctx, app),
        "detailPaneSidePortrait" => {
            // The pane below the rows leaves a shorter list than the pane
            // beside them, so the row count changes with it.
            push_detail_pane_side(ctx, app);
            crate::router::relayout(ctx, app);
        }
        "headerLogo" => {
            apply_header_logo(ctx, app);
            // The image row comes and goes with a custom logo.
            reseat_to(ctx, app, id);
        }
        "systemsLayout" => {
            app.global::<crate::Shell>()
                .set_systems_list_layout(value == "list" || value == "list-only");
            app.global::<crate::Shell>()
                .set_systems_list_only(value == "list-only");
            crate::router::refresh_layout(app);
            crate::systems::render(ctx, app);
        }
        "gamesLayout" => {
            crate::showcase::set_games_layout(app, value);
            crate::router::refresh_layout(app);
            crate::games::on_layout_changed(ctx, app);
        }
        _ => {}
    }
}

/// Every setting that is mirrored into `frontend.toml`.
pub(crate) fn mirror_of(s: &persist::SettingsState) -> zaparoo_core::config::SettingsMirror<'_> {
    zaparoo_core::config::SettingsMirror {
        resolution: &s.resolution,
        language: &s.language,
        orientation: &s.orientation,
        vertical_games_only: s.vertical_games_only,
        clock_format: &s.clock_format,
        interface_profile: &s.interface_profile,
        systems_browse_layout: &s.systems_browse_layout,
        games_browse_layout: &s.games_browse_layout,
        system_logo_style: &s.system_logo_style,
        color_scheme: &s.color_scheme,
        color_intensity: &s.color_intensity,
        metadata_scraper: &s.metadata_scraper,
        button_layout: &s.button_layout,
        mouse_enabled: s.mouse_enabled,
        reduce_motion: s.reduce_motion,
        menu_sounds: &s.menu_sounds,
        screen_reader: s.screen_reader,
        speech_speed: &s.speech_speed,
        speech_pitch: &s.speech_pitch,
        speech_volume: &s.speech_volume,
        speech_detail: &s.speech_detail,
        choose_profile_at_startup: s.choose_profile_at_startup,
        show_menu_row: s.show_menu_row,
        show_help_bar: s.show_help_bar,
        background_image: &s.background_image,
        game_background: &s.game_background,
        background_blur: s.background_blur,
        background_dim: s.background_dim,
        background_list_style: &s.background_list_style,
        header_logo: &s.header_logo,
        header_logo_image: &s.header_logo_image,
        debug_logging: s.debug_logging,
        screensaver_timeout: &s.screensaver_timeout,
        screensaver_style: &s.screensaver_style,
        screensaver_bouncing: &s.screensaver_bouncing,
        screensaver_games: &s.screensaver_games,
        screensaver_artwork: &s.screensaver_artwork,
        media_image_type: &s.media_image_type,
        favorites_grouping: &s.favorites_grouping,
        show_hidden: s.show_hidden,
        show_original_filenames: s.show_original_filenames,
        show_tags: s.show_tags,
        music_track_name: s.music_track_name,
        music_visualizer: s.music_visualizer,
        music_visualizer_style: &s.music_visualizer_style,
        list_left_right: &s.list_left_right,
        detail_pane_side: &s.detail_pane_side,
        detail_pane_side_portrait: &s.detail_pane_side_portrait,
        hub_tile_size: &s.hub_tile_size,
        grid_tile_size: &s.grid_tile_size,
        start_screen: &s.start_screen,
        swap_confirm_cancel: s.swap_confirm_cancel,
        swap_options_view: s.swap_options_view,
        region: &s.region,
        mister_names: s.mister_names,
        crt_video_standard: &s.crt_video_standard,
        crt_aspect: &s.crt_aspect,
        crt_h_offset: s.crt_h_offset,
        crt_v_offset: s.crt_v_offset,
        crt_h_size: s.crt_h_size,
        crt_margin_h: s.crt_margin_h,
        crt_margin_v: s.crt_margin_v,
    }
}

/// Mirror the durable settings into `frontend.toml` before there is an app
/// to report a failure on. Whether the file took them.
#[cfg(feature = "mister")]
pub fn mirror_to_config(settings: &persist::SettingsState) -> bool {
    let path = zaparoo_core::platform_paths::config_file_path();
    zaparoo_core::config::save_settings_mirror(&path, mirror_of(settings))
        .inspect_err(|e| tracing::warn!("could not mirror settings to config: {e}"))
        .is_ok()
}

/// Persist the state file and mirror the durable half into
/// `frontend.toml`.
pub fn save(ctx: &Ctx, app: &App) {
    // A config file with a fault in it has had its own warning.
    if !try_save(ctx) && crate::router::config_writable(ctx) {
        crate::router::report_action_error(ctx, app, "setting", "");
    }
}

/// `save`, leaving it to the caller to say that the config file did not take
/// the settings.
pub fn try_save(ctx: &Ctx) -> bool {
    let snapshot = {
        let shared = lock(&ctx.shared);
        shared.persist.clone()
    };
    persist::save(&snapshot);
    if !crate::router::config_writable(ctx) {
        return false;
    }
    let mirror = mirror_of(&snapshot.settings);
    if let Err(e) = zaparoo_core::config::save_settings_mirror(&ctx.config_path, mirror) {
        tracing::warn!("could not mirror settings to config: {e}");
        return false;
    }
    true
}

/// Mirror semantic rows, then fit both route endpoints to the CRT's own geometry.
#[cfg(feature = "mister")]
pub(crate) fn mirror_geometry(primary: &App, crt: &App) {
    let source = primary.global::<SettingsView>();
    let target = crt.global::<SettingsView>();
    let sizing = crt.global::<crate::Sizing>();
    let inputs = crate::sizing::Scene::of(
        crt,
        f64::from(sizing.get_screen_width()),
        f64::from(sizing.get_screen_height()),
        true,
    )
    .inputs();
    let grid = rules::root_grid(
        &inputs,
        crt.global::<crate::Shell>().get_orientation() != crate::Orientation::Horizontal,
        // Only an embedded build has a host with folders to give.
        rules::root_pages(crate::retro_achievements::available(), false).count(),
    );
    target.set_columns(grid.columns);
    target.set_rows_count(grid.rows);
    target.set_cell_width(grid.fit.cell_width as f32);
    target.set_cell_height(grid.fit.cell_height as f32);
    target.set_block_offset_x(grid.fit.block_offset_x as f32);
    target.set_block_offset_y(grid.fit.block_offset_y as f32);
    target.set_grid_y(grid.y as f32);
    target.set_grid_height(grid.height as f32);
    let geometry = rules::page_geometry(&inputs);
    push_page_geometry(&target, &geometry);
    let viewport = geometry.rows_viewport as f32;
    let (rows, scroll, shown) =
        mirrored_rows(&source.get_rows(), source.get_index(), viewport, &geometry);
    crate::view_model::publish(&target.get_rows(), rows, |rows| target.set_rows(rows));
    target.set_scroll(scroll);
    target.set_rows_height(viewport);
    target.set_rows_clip_height(shown);
    let (rows, scroll, shown) = mirrored_rows(
        &source.get_outgoing_rows(),
        source.get_outgoing_index(),
        viewport,
        &geometry,
    );
    crate::view_model::publish(&target.get_outgoing_rows(), rows, |rows| {
        target.set_outgoing_rows(rows);
    });
    target.set_outgoing_scroll(scroll);
    target.set_outgoing_rows_height(viewport);
    target.set_outgoing_rows_clip_height(shown);
    crate::controllers::mirror_layout(primary, crt, &inputs);
}

#[cfg(feature = "mister")]
fn mirrored_rows(
    rows: &ModelRc<SettingsRow>,
    index: i32,
    viewport: f32,
    m: &rules::PageGeometry,
) -> (Vec<SettingsRow>, f32, f32) {
    use slint::Model;
    let mut offset = 0;
    let rows: Vec<_> = rows
        .iter()
        .map(|mut row| {
            let height = if row.kind == crate::RowKind::Header {
                m.header_height
            } else {
                m.row_height
                    + if row.status_key == crate::ActionStatus::None {
                        0
                    } else {
                        m.action_band_height
                    }
            };
            row.y_offset = offset as f32;
            row.height = height as f32;
            offset += height;
            row
        })
        .collect();
    let (scroll, shown) = band_extent(&rows, index.max(0) as usize, viewport, m.pad as f32);
    (rows, scroll, shown)
}

// ---------- Pointer ----------

fn focus(ctx: &Ctx, app: &App, index: usize) -> bool {
    let shell = app.global::<crate::Shell>();
    if shell.get_transitioning() || crate::press_feedback::pending(app) {
        return false;
    }
    let (_, rows, _) = page_rows_now(ctx, app);
    if !rows.get(index).is_some_and(|r| r.is_navigable()) {
        return false;
    }
    app.global::<SettingsView>()
        .set_index(i32::try_from(index).unwrap_or(0));
    true
}

pub fn bind_input(ctx: &Arc<Ctx>, app: &App) {
    let input = app.global::<SettingsInput>();
    let weak = app.as_weak();
    let ctx_page = ctx.clone();
    input.on_page_requested(move |delta| {
        let Some(app) = weak.upgrade() else {
            return;
        };
        if delta != 0 && app.global::<crate::Shell>().get_active_screen() == crate::Screen::Settings
        {
            crate::router::handle_action(
                &ctx_page,
                &app,
                if delta < 0 {
                    actions::UP
                } else {
                    actions::DOWN
                },
            );
        }
    });
    {
        let ctx = ctx.clone();
        let weak = app.as_weak();
        input.on_row_swiped(move |way| {
            use slint::Model as _;
            let Some(app) = weak.upgrade() else {
                return;
            };
            let view = app.global::<SettingsView>();
            let spans: Vec<(f32, f32)> = view
                .get_rows()
                .iter()
                .map(|row| (row.y_offset, row.height))
                .collect();
            let (_, rows, _) = page_rows_now(&ctx, &app);
            let geometry = page_geometry(&app);
            let next = rules::swiped_to(
                &spans,
                |index| rows.get(index).is_some_and(|row| row.is_navigable()),
                view.get_scroll(),
                way,
                geometry.rows_viewport as f32,
                geometry.pad as f32,
            );
            // Unlike a hover, a swipe moves the page under the cursor.
            if next.is_some_and(|index| focus(&ctx, &app, index)) {
                render(&ctx, &app);
                remember_focus(&ctx, &app);
            }
        });
    }
    for (hover, accept) in [(true, false), (false, true)] {
        let ctx = ctx.clone();
        let weak = app.as_weak();
        let handler = move |i: i32| {
            let Some(app) = weak.upgrade() else {
                return;
            };
            let Ok(index) = usize::try_from(i) else {
                return;
            };
            if focus(&ctx, &app, index) && accept {
                crate::router::handle_action(&ctx, &app, actions::ACCEPT);
            }
        };
        if hover {
            input.on_row_hovered(handler.clone());
            input.on_cell_hovered(handler);
        } else {
            input.on_row_clicked(handler.clone());
            input.on_cell_clicked(handler);
        }
    }
}

#[cfg(test)]
mod status_tests {
    use super::action_status;
    use zaparoo_core::store::MediaStatusState;

    #[test]
    fn qt_action_status_priority_and_idle_counts() {
        let mut ms = MediaStatusState {
            total_media: 1000,
            scrape_total_scraped: 200,
            ..Default::default()
        };
        assert_eq!(
            action_status(&ms, "updateMediaDb"),
            (crate::ActionStatus::Indexed, 1000)
        );
        assert_eq!(
            action_status(&ms, "runScraper"),
            (crate::ActionStatus::Imported, 200)
        );
        ms.indexing = true;
        assert_eq!(
            action_status(&ms, "updateMediaDb"),
            (crate::ActionStatus::Running, 0)
        );
        ms.paused = true;
        assert_eq!(
            action_status(&ms, "updateMediaDb"),
            (crate::ActionStatus::Paused, 0)
        );
        ms.optimizing = true;
        assert_eq!(
            action_status(&ms, "updateMediaDb"),
            (crate::ActionStatus::Optimizing, 0)
        );
        ms.scraping = true;
        assert_eq!(
            action_status(&ms, "runScraper"),
            (crate::ActionStatus::Running, 0)
        );
        ms.scrape_paused = true;
        assert_eq!(
            action_status(&ms, "runScraper"),
            (crate::ActionStatus::Paused, 0)
        );
        assert_eq!(
            action_status(&ms, "uploadLog"),
            (crate::ActionStatus::None, 0)
        );
        assert_eq!(
            action_status(&MediaStatusState::default(), "runScraper"),
            (crate::ActionStatus::None, 0)
        );
    }

    /// Every English row description fits the hint band's two lines at
    /// 240p (`docs/content-style.md` → "Adding a setting").
    #[test]
    fn every_description_fits_the_240p_hint_band() {
        const MAX_CHARS: usize = 64;
        let source = include_str!("../ui/settings.slint");
        let body = source
            .split_once("public pure function description(id: string)")
            .and_then(|(_, rest)| rest.split_once("\n    }\n"))
            .map_or("", |(body, _)| body);
        let mut seen = 0;
        for text in body
            .split("@tr(\"")
            .skip(1)
            .filter_map(|rest| rest.split_once("\")").map(|(text, _)| text))
        {
            seen += 1;
            assert!(
                text.chars().count() <= MAX_CHARS,
                "{} chars, over {MAX_CHARS}: {text}",
                text.chars().count()
            );
        }
        assert!(seen > 40, "found only {seen} descriptions");
    }
}
