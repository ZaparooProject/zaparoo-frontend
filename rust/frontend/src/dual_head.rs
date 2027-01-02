// Zaparoo Frontend
// Copyright (c) 2026 Wizzo Pty Ltd and the Zaparoo Project contributors.
// SPDX-License-Identifier: LicenseRef-PolyForm-Noncommercial-1.0.0

//! State projection from the input-owning HDMI component into the
//! view-only CRT component used by `MiSTer` dual-head mode.

use crate::{
    App, Buttons, CoreUiView, GameEditView, GameInfoView, GamesView, GridCell, HubView, Motion,
    Overlays, SettingsView, Shell, Status, SystemsView,
};
use slint::{ComponentHandle as _, Model as _, ModelRc, VecModel};

macro_rules! set_if_changed {
    ($target:expr, $get:ident => $set:ident, $value:expr) => {{
        let value = $value;
        if $target.$get() != value {
            $target.$set(value);
        }
    }};
}

macro_rules! copy_properties {
    ($source:expr, $target:expr; $($get:ident => $set:ident),+ $(,)?) => {
        $(
            set_if_changed!($target, $get => $set, $source.$get());
        )+
    };
}

trait MirrorRow: Clone + 'static {
    fn same_content(&self, other: &Self) -> bool;
}

fn same_image(left: &slint::Image, right: &slint::Image) -> bool {
    left == right || (left.size().width == 0 && right.size().width == 0)
}

impl MirrorRow for GridCell {
    fn same_content(&self, other: &Self) -> bool {
        crate::view_model::same_cell(self, other)
    }
}

/// Project only the source page that fits the CRT grid. Returning
/// `None` preserves the existing `ModelRc`, which avoids invalidating
/// the CRT scene on every 16 ms mirror tick while source rows are idle.
fn project_page<T: MirrorRow>(
    model: &ModelRc<T>,
    current: &ModelRc<T>,
    selected: i32,
    capacity: i32,
) -> (Option<ModelRc<T>>, i32, usize) {
    let capacity = capacity.max(1) as usize;
    let selected = (selected.max(0) as usize).min(model.row_count().saturating_sub(1));
    let start = selected / capacity * capacity;
    let end = (start + capacity).min(model.row_count());
    let unchanged = current.row_count() == end - start
        && (start..end).all(|row| {
            model
                .row_data(row)
                .zip(current.row_data(row - start))
                .is_some_and(|(source, target)| source.same_content(&target))
        });
    let projected = if unchanged {
        None
    } else {
        let rows = (start..end)
            .filter_map(|row| model.row_data(row))
            .collect::<Vec<_>>();
        Some(ModelRc::new(VecModel::from(rows)))
    };
    (
        projected,
        i32::try_from(selected - start).unwrap_or(0),
        model.row_count().div_ceil(capacity),
    )
}

/// The file browser at the CRT head's own geometry: its grid or list fitted
/// to the CRT scene, showing the slice of the HDMI page around the focus.
/// A page turn cuts on the CRT head, as a grid larger than its page would.
fn mirror_file_browser(primary: &App, crt: &App) {
    let source = primary.global::<crate::FileBrowserView>();
    let target = crt.global::<crate::FileBrowserView>();
    copy_properties!(source, target;
        get_mode => set_mode,
        get_title => set_title,
        get_places => set_places,
        get_state => set_state,
        get_focus_ready => set_focus_ready,
        get_focused_opens => set_focused_opens,
        get_focused_picks => set_focused_picks,
        get_has_menu => set_has_menu,
        get_count => set_count,
        get_current_index => set_current_index,
        get_label_name => set_label_name,
        get_activate_pulse => set_activate_pulse,
        get_release_pulse => set_release_pulse,
        get_rail_visible => set_rail_visible,
        get_rail_letters => set_rail_letters,
        get_rail_index => set_rail_index,
        get_rail_letter => set_rail_letter,
    );
    target.set_rail_fraction(source.get_rail_fraction());
    let sizing = crt.global::<crate::Sizing>();
    let scene = crate::sizing::Scene::of(
        crt,
        f64::from(sizing.get_screen_width()),
        f64::from(sizing.get_screen_height()),
        true,
    );
    let inputs = scene.inputs();
    if source.get_mode() == crate::FileBrowserMode::Images {
        let g = crate::games::grid_geometry_for(&inputs, crate::GamesMode::Favorites, 0);
        let capacity = g.columns * g.rows;
        let selected = source.get_current_index().max(0);
        let (cells, local, _) = project_page(
            &source.get_cells(),
            &target.get_cells(),
            source.get_selected_local(),
            capacity,
        );
        if let Some(cells) = cells {
            target.set_cells(cells);
        }
        set_if_changed!(target, get_selected_local => set_selected_local, local);
        set_if_changed!(target, get_columns => set_columns, g.columns);
        set_if_changed!(target, get_rows => set_rows, g.rows);
        // The page cue on the CRT's own scale: its pages of the whole
        // folder, not of the HDMI page on show.
        let capacity = capacity.max(1);
        let page = selected / capacity;
        let total = (source.get_count().max(0) + capacity - 1) / capacity;
        let total = total.max(1);
        set_if_changed!(target, get_page => set_page, page);
        set_if_changed!(target, get_total_pages => set_total_pages, total);
        set_if_changed!(target, get_has_pages_above => set_has_pages_above, page > 0);
        set_if_changed!(target, get_has_pages_below => set_has_pages_below, page + 1 < total);
        target.set_cell_width(g.fit.cell_width as f32);
        target.set_cell_height(g.fit.cell_height as f32);
        target.set_block_offset_x(g.fit.block_offset_x as f32);
        target.set_block_offset_y(g.fit.block_offset_y as f32);
        target.set_grid_y(g.grid_y as f32);
        target.set_grid_height(g.grid_height as f32);
        target.set_label_y(g.label_y as f32);
        target.set_label_height(g.label_height as f32);
    } else {
        let g = crate::games::list_geometry_for(&inputs, true, false, 0);
        let capacity = i32::try_from(g.visible_rows.max(1)).unwrap_or(1);
        let (rows, selected, _) = project_page(
            &source.get_list_rows(),
            &target.get_list_rows(),
            source.get_list_sel(),
            capacity,
        );
        if let Some(rows) = rows {
            target.set_list_rows(rows);
        }
        set_if_changed!(target, get_list_sel => set_list_sel, selected);
        set_if_changed!(target, get_list_view_top => set_list_view_top, 0);
        set_if_changed!(target, get_list_scroll_top => set_list_scroll_top, 0);
        set_if_changed!(target, get_list_glide => set_list_glide, false);
        copy_properties!(source, target;
            get_list_page => set_list_page,
            get_list_total_pages => set_list_total_pages,
            get_has_items_above => set_has_items_above,
            get_has_items_below => set_has_items_below,
        );
        target.set_list_x(g.card_x as f32);
        target.set_list_y(g.card_y as f32);
        target.set_list_width(g.card_width as f32);
        target.set_list_height(g.card_height as f32);
        target.set_list_row_height(g.row_height as f32);
    }
}

/// Credits at the CRT head's own geometry: its list fitted to the CRT
/// scene, showing the slice of the HDMI list around the focus, and the
/// reading page at the same point of its text.
fn mirror_credits(primary: &App, crt: &App) {
    let source = primary.global::<crate::CreditsView>();
    let target = crt.global::<crate::CreditsView>();
    copy_properties!(source, target;
        get_page => set_page,
        get_focus_ready => set_focus_ready,
        get_count => set_count,
        get_current_index => set_current_index,
        get_title => set_title,
        get_blocks => set_blocks,
        get_scroll_milli => set_scroll_milli,
    );
    let sizing = crt.global::<crate::Sizing>();
    let scene = crate::sizing::Scene::of(
        crt,
        f64::from(sizing.get_screen_width()),
        f64::from(sizing.get_screen_height()),
        true,
    );
    let g = crate::games::list_geometry_for(&scene.inputs(), true, false, 0);
    let capacity = i32::try_from(g.visible_rows.max(1)).unwrap_or(1);
    let (rows, selected, _) = project_page(
        &source.get_list_rows(),
        &target.get_list_rows(),
        source.get_list_sel(),
        capacity,
    );
    if let Some(rows) = rows {
        target.set_list_rows(rows);
    }
    set_if_changed!(target, get_list_sel => set_list_sel, selected);
    set_if_changed!(target, get_list_view_top => set_list_view_top, 0);
    set_if_changed!(target, get_list_scroll_top => set_list_scroll_top, 0);
    set_if_changed!(target, get_list_glide => set_list_glide, false);
    copy_properties!(source, target;
        get_list_page => set_list_page,
        get_list_total_pages => set_list_total_pages,
        get_has_items_above => set_has_items_above,
        get_has_items_below => set_has_items_below,
    );
    target.set_list_x(g.card_x as f32);
    target.set_list_y(g.card_y as f32);
    target.set_list_width(g.card_width as f32);
    target.set_list_height(g.card_height as f32);
    target.set_list_row_height(g.row_height as f32);
}

/// Add item at the CRT head's own geometry: its list fitted to the CRT
/// scene, showing the slice of the HDMI list around the focus, beside the
/// same item's detail pane.
fn mirror_hub_items(primary: &App, crt: &App) {
    let source = primary.global::<crate::HubItemsView>();
    let target = crt.global::<crate::HubItemsView>();
    copy_properties!(source, target;
        get_settings_pages => set_settings_pages,
        get_focus_ready => set_focus_ready,
        get_count => set_count,
        get_current_index => set_current_index,
        get_opens => set_opens,
        get_detail_title => set_detail_title,
        get_detail_description => set_detail_description,
        get_detail_glyph => set_detail_glyph,
        get_detail_rows => set_detail_rows,
    );
    let sizing = crt.global::<crate::Sizing>();
    let scene = crate::sizing::Scene::of(
        crt,
        f64::from(sizing.get_screen_width()),
        f64::from(sizing.get_screen_height()),
        true,
    );
    // Rotation turns both heads, and the pane sits where the HDMI one does.
    let inputs = scene.inputs();
    let rotated = inputs.swap_percentage_axes;
    let side = primary.global::<Shell>().get_detail_pane_side();
    let pane = Some(crate::state_types::pane_side_rule(side));
    let g = zaparoo_app::media_list::scene_list_geometry(
        &inputs,
        rotated,
        0,
        zaparoo_app::media_list::list_visible_rows(true, rotated, pane),
        pane,
    );
    let capacity = i32::try_from(g.visible_rows.max(1)).unwrap_or(1);
    let (rows, selected, _) = project_page(
        &source.get_list_rows(),
        &target.get_list_rows(),
        source.get_list_sel(),
        capacity,
    );
    if let Some(rows) = rows {
        target.set_list_rows(rows);
    }
    set_if_changed!(target, get_list_sel => set_list_sel, selected);
    set_if_changed!(target, get_list_view_top => set_list_view_top, 0);
    set_if_changed!(target, get_list_scroll_top => set_list_scroll_top, 0);
    set_if_changed!(target, get_list_glide => set_list_glide, false);
    copy_properties!(source, target;
        get_list_page => set_list_page,
        get_list_total_pages => set_list_total_pages,
        get_has_items_above => set_has_items_above,
        get_has_items_below => set_has_items_below,
    );
    target.set_list_x(g.card_x as f32);
    target.set_list_y(g.card_y as f32);
    target.set_list_width(g.card_width as f32);
    target.set_list_height(g.card_height as f32);
    target.set_list_row_height(g.row_height as f32);
}

/// The Game picker at the CRT head's own geometry: always one pane, the
/// one the HDMI head has the cursor in, each list showing the slice of
/// the HDMI list around its focus.
fn mirror_game_picker(primary: &App, crt: &App) {
    let source = primary.global::<crate::GamePickerView>();
    let target = crt.global::<crate::GamePickerView>();
    copy_properties!(source, target;
        get_purpose => set_purpose,
        get_pane => set_pane,
        get_games_state => set_games_state,
        get_source_name => set_source_name,
        get_count => set_count,
        get_current_index => set_current_index,
        get_before => set_before,
        get_at => set_at,
        get_after => set_after,
        get_keys => set_keys,
        get_key_rows => set_key_rows,
        get_key_index => set_key_index,
        get_pressed_key => set_pressed_key,
        get_key_kind => set_key_kind,
        get_can_search => set_can_search,
    );
    set_if_changed!(target, get_two_panes => set_two_panes, false);
    let keyboard = source.get_pane() == crate::PickerPane::Keyboard;
    set_if_changed!(target, get_keyboard_shown => set_keyboard_shown, keyboard);
    let sizing = crt.global::<crate::Sizing>();
    let scene = crate::sizing::Scene::of(
        crt,
        f64::from(sizing.get_screen_width()),
        f64::from(sizing.get_screen_height()),
        true,
    );
    let g = crate::games::list_geometry_for(&scene.inputs(), true, false, 0);
    let capacity = i32::try_from(g.visible_rows.max(1)).unwrap_or(1);
    macro_rules! project_list {
        ($view:ident) => {{
            let source = primary.global::<crate::$view>();
            let target = crt.global::<crate::$view>();
            let (rows, selected, _) = project_page(
                &source.get_list_rows(),
                &target.get_list_rows(),
                source.get_list_sel(),
                capacity,
            );
            if let Some(rows) = rows {
                target.set_list_rows(rows);
            }
            set_if_changed!(target, get_list_sel => set_list_sel, selected);
            set_if_changed!(target, get_list_view_top => set_list_view_top, 0);
            set_if_changed!(target, get_list_scroll_top => set_list_scroll_top, 0);
            set_if_changed!(target, get_list_glide => set_list_glide, false);
        }};
    }
    project_list!(PickerSourcesView);
    project_list!(PickerGamesView);
    target.set_card_x(g.card_x as f32);
    target.set_card_y(g.card_y as f32);
    target.set_card_width(g.card_width as f32);
    target.set_card_height(g.card_height as f32);
    target.set_row_height(g.row_height as f32);
}

/// "Who is playing?" at the CRT head's own geometry, showing the slice of
/// the HDMI list around its focus.
fn mirror_profile_picker(primary: &App, crt: &App) {
    let source = primary.global::<crate::ProfilePickerView>();
    let target = crt.global::<crate::ProfilePickerView>();
    let sizing = crt.global::<crate::Sizing>();
    let scene = crate::sizing::Scene::of(
        crt,
        f64::from(sizing.get_screen_width()),
        f64::from(sizing.get_screen_height()),
        true,
    );
    let g = crate::games::list_geometry_for(&scene.inputs(), true, false, 0);
    let capacity = i32::try_from(g.visible_rows.max(1)).unwrap_or(1);
    let (rows, selected, _) = project_page(
        &source.get_list_rows(),
        &target.get_list_rows(),
        source.get_list_sel(),
        capacity,
    );
    if let Some(rows) = rows {
        target.set_list_rows(rows);
    }
    set_if_changed!(target, get_list_sel => set_list_sel, selected);
    set_if_changed!(target, get_list_view_top => set_list_view_top, 0);
    set_if_changed!(target, get_list_scroll_top => set_list_scroll_top, 0);
    set_if_changed!(target, get_list_glide => set_list_glide, false);
    target.set_card_x(g.card_x as f32);
    target.set_card_y(g.card_y as f32);
    target.set_card_width(g.card_width as f32);
    target.set_card_height(g.card_height as f32);
    target.set_row_height(g.row_height as f32);
}

/// The first start, which lays itself out from the scene it is on.
fn mirror_first_start(primary: &App, crt: &App) {
    let source = primary.global::<crate::FirstStartView>();
    let target = crt.global::<crate::FirstStartView>();
    copy_properties!(source, target;
        get_page => set_page,
        get_index => set_index,
        get_problem => set_problem,
        get_folders => set_folders,
        get_nothing_found => set_nothing_found,
        get_job => set_job,
        get_games => set_games,
        get_games_number => set_games_number,
        get_step => set_step,
        get_total => set_total,
    );
    // The rows hold no geometry of their own: both heads draw one model.
    if target.get_rows() != source.get_rows() {
        target.set_rows(source.get_rows());
    }
}

/// The music player at the CRT head's own geometry: the now-playing card
/// and its list solved for the CRT scene, showing the slice of the HDMI
/// list around the focus.
fn mirror_music(primary: &App, crt: &App) {
    let source = primary.global::<crate::MusicView>();
    let target = crt.global::<crate::MusicView>();
    copy_properties!(source, target;
        get_page => set_page,
        get_focus_ready => set_focus_ready,
        get_has_track => set_has_track,
        get_title => set_title,
        get_artist => set_artist,
        get_album => set_album,
        get_playlist_name => set_playlist_name,
        get_track_number => set_track_number,
        get_track_total => set_track_total,
        get_playback => set_playback,
        get_has_cover => set_has_cover,
        get_position_text => set_position_text,
        get_duration_text => set_duration_text,
        get_progress_milli => set_progress_milli,
        get_up_next => set_up_next,
        get_shuffle => set_shuffle,
        get_repeat => set_repeat,
        get_control_index => set_control_index,
        get_state => set_state,
        get_library_title => set_library_title,
        get_library_top => set_library_top,
        get_focused_opens => set_focused_opens,
        get_count => set_count,
        get_current_index => set_current_index,
        get_activate_pulse => set_activate_pulse,
        get_release_pulse => set_release_pulse,
        get_rail_visible => set_rail_visible,
        get_rail_letters => set_rail_letters,
        get_rail_index => set_rail_index,
        get_rail_letter => set_rail_letter,
        get_primary => set_primary,
        get_visualizer_on => set_visualizer_on,
        get_visualizer_style => set_visualizer_style,
    );
    // The level model is written in place at the frame rate: both heads
    // share the one model rather than copying it.
    target.set_levels(source.get_levels());
    let cover = source.get_cover();
    if !same_image(&target.get_cover(), &cover) {
        target.set_cover(cover);
    }
    target.set_buttons(source.get_buttons());
    target.set_rail_fraction(source.get_rail_fraction());
    let sizing = crt.global::<crate::Sizing>();
    let scene = crate::sizing::Scene::of(
        crt,
        f64::from(sizing.get_screen_width()),
        f64::from(sizing.get_screen_height()),
        true,
    );
    let inputs = scene.inputs();
    // The CRT head draws the 240p layout, which has no chip row.
    let layout = crate::music_layout::layout_for(
        &inputs,
        false,
        source.get_page() != crate::MusicPage::Playlist,
    );
    crate::music_layout::push_layout(&target, &layout);
    let capacity = i32::try_from(layout.list.visible_rows.max(1)).unwrap_or(1);
    let (rows, selected, _) = project_page(
        &source.get_list_rows(),
        &target.get_list_rows(),
        source.get_list_sel(),
        capacity,
    );
    if let Some(rows) = rows {
        target.set_list_rows(rows);
    }
    set_if_changed!(target, get_list_sel => set_list_sel, selected);
    set_if_changed!(target, get_list_view_top => set_list_view_top, 0);
    set_if_changed!(target, get_list_scroll_top => set_list_scroll_top, 0);
    set_if_changed!(target, get_list_glide => set_list_glide, false);
    copy_properties!(source, target;
        get_list_total_pages => set_list_total_pages,
        get_has_items_above => set_has_items_above,
        get_has_items_below => set_has_items_below,
    );
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
enum TransitionPhase {
    #[default]
    Idle,
    Active,
    Rearm,
}

#[derive(Default)]
struct SyncState {
    hub: TransitionPhase,
    systems: TransitionPhase,
    games: TransitionPhase,
    /// Screen the CRT head last resolved its layout profile for.
    layout_screen: Option<crate::Screen>,
}

/// Copy router-owned state while leaving profile-specific geometry
/// (`Sizing`, grid shapes, and visible-row count) under CRT ownership.
#[allow(
    clippy::too_many_lines,
    reason = "explicit property inventory makes missing mirror state reviewable"
)]
#[allow(
    clippy::float_cmp,
    reason = "the float compares are change detection on a mirrored property, not numeric equality"
)]
fn sync_with_state(primary: &App, crt: &App, state: &mut SyncState) {
    let source = primary.global::<Shell>();
    let target = crt.global::<Shell>();
    set_if_changed!(target, get_active_screen => set_active_screen, source.get_active_screen());
    copy_properties!(source, target;
        get_transitioning => set_transitioning,
        get_transition_cue => set_transition_cue,
        get_transition_target => set_transition_target,
        get_status_text => set_status_text,
        get_clock_text => set_clock_text,
        get_header_clock => set_header_clock,
        get_clock_sample => set_clock_sample,
        get_status_keys => set_status_keys,
        get_wifi_pending => set_wifi_pending,
        get_status_icons_enabled => set_status_icons_enabled,
        get_music_playing => set_music_playing,
        get_music_track => set_music_track,
        get_controller_battery_low => set_controller_battery_low,
        get_controller_batteries => set_controller_batteries,
        get_has_battery => set_has_battery,
        get_battery_percent => set_battery_percent,
        get_profile_name => set_profile_name,
        get_playtime_hours => set_playtime_hours,
        get_playtime_minutes => set_playtime_minutes,
        get_kiosk_lock => set_kiosk_lock,
        get_kiosk_hours => set_kiosk_hours,
        get_kiosk_minutes => set_kiosk_minutes,
        get_boot_curtain => set_boot_curtain,
        get_boot_complete => set_boot_complete,
        get_boot_status => set_boot_status,
        get_reduce_motion => set_reduce_motion,
        get_mouse_enabled => set_mouse_enabled,
        get_saver_armed => set_saver_armed,
        get_orientation => set_orientation,
        get_browse_list_layout => set_browse_list_layout,
        get_browse_list_only => set_browse_list_only,
        get_browse_showcase => set_browse_showcase,
        get_systems_list_layout => set_systems_list_layout,
        get_detail_pane_side => set_detail_pane_side,
        get_is_mister => set_is_mister,
        get_crt_enabled => set_crt_enabled,
        get_crt_standard => set_crt_standard,
    );
    // The header logo: both heads draw a custom image from the one source
    // `brand` keeps, so its mode, aspect and revision are all they need.
    let brand = primary.global::<crate::Brand>();
    let crt_brand = crt.global::<crate::Brand>();
    copy_properties!(brand, crt_brand;
        get_mode => set_mode,
        get_custom_aspect => set_custom_aspect,
        get_revision => set_revision,
    );
    // The screensaver: the primary head resolves and steps the style, the
    // CRT head draws the same state. The sprite and outline models are
    // shared, so they mirror by pointer; `aspect` lets the CRT spread the
    // primary's layout across its own width.
    let saver = primary.global::<crate::Saver>();
    let crt_saver = crt.global::<crate::Saver>();
    copy_properties!(saver, crt_saver;
        get_style => set_style,
        get_bouncing => set_bouncing,
        get_aspect => set_aspect,
        get_source_height => set_source_height,
        get_aquarium_water => set_aquarium_water,
        get_aquarium_sand => set_aquarium_sand,
        get_aquarium_sand_top => set_aquarium_sand_top,
        get_aquarium_fish_row => set_aquarium_fish_row,
        get_aquarium_crt_fish_count => set_aquarium_crt_fish_count,
        get_sprites => set_sprites,
        get_fade => set_fade,
        get_frame => set_frame,
        get_card_image => set_card_image,
        get_score_left => set_score_left,
        get_score_right => set_score_right,
        get_shift_x => set_shift_x,
        get_shift_y => set_shift_y,
        get_pass_logo => set_pass_logo,
        get_pass_title => set_pass_title,
        get_pass_clock => set_pass_clock,
        get_pass_progress => set_pass_progress,
        get_pass_y => set_pass_y,
        get_slide_image => set_slide_image,
        get_slide_logo => set_slide_logo,
        get_slide_title => set_slide_title,
        get_slide_left => set_slide_left,
    );
    // The accepted margins, which the calibration page leaves alone until it
    // closes. The CRT head's window re-solves when they change its scene.
    let sizing = primary.global::<crate::Sizing>();
    copy_properties!(sizing, crt.global::<crate::Sizing>();
        get_crt_margin_h => set_crt_margin_h,
        get_crt_margin_v => set_crt_margin_v,
    );
    // The help bar and grid tile size settings are sizing inputs, and the CRT
    // head owns its own `Sizing`: copy them and re-solve that head's scene
    // when one changes. The Hub's tile size is not copied: the CRT shows the
    // HDMI head's Hub page.
    let help_bar = primary.global::<crate::Sizing>().get_help_bar_enabled();
    let grid_tile_size = primary.global::<crate::Sizing>().get_grid_tile_size();
    let crt_sizing = crt.global::<crate::Sizing>();
    if crt_sizing.get_help_bar_enabled() != help_bar
        || crt_sizing.get_grid_tile_size() != grid_tile_size
    {
        crt_sizing.set_help_bar_enabled(help_bar);
        crt_sizing.set_grid_tile_size(grid_tile_size);
        let scene = crate::sizing::Scene::of(
            crt,
            f64::from(crt_sizing.get_screen_width()),
            f64::from(crt_sizing.get_screen_height()),
            true,
        );
        crate::sizing::apply_scene(crt, scene);
    }

    // The CRT head resolves its own layout profile (its scene is the
    // 240p tier) whenever the mirrored screen changes.
    let screen = target.get_active_screen();
    if Some(screen) != state.layout_screen {
        state.layout_screen = Some(screen);
        let sizing = crt.global::<crate::Sizing>();
        let scene = crate::sizing::Scene::of(
            crt,
            f64::from(sizing.get_screen_width()),
            f64::from(sizing.get_screen_height()),
            true,
        );
        crate::sizing::refresh_layout(crt, scene);
    }

    let source = primary.global::<crate::StartView>();
    let target = crt.global::<crate::StartView>();
    copy_properties!(source, target;
        get_mode => set_mode,
        get_prompt_shown => set_prompt_shown,
        get_image_pending => set_image_pending,
        get_has_image => set_has_image,
        get_image => set_image,
    );

    let source = primary.global::<Status>();
    let target = crt.global::<Status>();
    copy_properties!(source, target;
        get_kind => set_kind,
        get_arg => set_arg,
        get_arg2 => set_arg2,
        get_is_error => set_is_error,
        get_link_trouble => set_link_trouble,
        get_show_track => set_show_track,
        get_paused => set_paused,
        get_total_known => set_total_known,
        get_current_step => set_current_step,
        get_total_steps => set_total_steps,
        get_percent => set_percent,
    );

    let source = primary.global::<Buttons>();
    let target = crt.global::<Buttons>();
    copy_properties!(source, target;
        get_style => set_style,
        get_confirm => set_confirm,
        get_cancel => set_cancel,
        get_options => set_options,
        get_menu => set_menu,
    );

    let source = primary.global::<Motion>();
    let target = crt.global::<Motion>();
    copy_properties!(source, target;
        get_enabled => set_enabled,
        get_epoch => set_epoch,
    );

    // The CRT head shows the HDMI head's page at its own geometry: the
    // page shape follows the primary. Per-head page re-slicing is not
    // implemented.
    let source = primary.global::<HubView>();
    let target = crt.global::<HubView>();
    copy_properties!(source, target;
        get_hub_error => set_hub_error,
        get_loaded => set_loaded,
        get_catalog_empty => set_catalog_empty,
        get_indexing => set_indexing,
        get_selected_local => set_selected_local,
        get_columns => set_columns,
        get_rows => set_rows,
        get_page => set_page,
        get_total_pages => set_total_pages,
        get_has_pages_above => set_has_pages_above,
        get_has_pages_below => set_has_pages_below,
        get_label_key => set_label_key,
        get_label_name => set_label_name,
        get_label_custom => set_label_custom,
        get_label_reason => set_label_reason,
        get_label_visible => set_label_visible,
        get_focused_is_category => set_focused_is_category,
        get_focus_ready => set_focus_ready,
        get_move_armed => set_move_armed,
        get_held_local => set_held_local,
        get_move_origins => set_move_origins,
        get_move_pulse => set_move_pulse,
        get_options_available => set_options_available,
        get_transition_target_index => set_transition_target_index,
    );
    let hub_transition =
        source.get_cached_transition() || source.get_page_slide().abs() > f32::EPSILON;
    if hub_transition {
        target.set_selected_local(-1);
        target.set_held_local(-1);
        if state.hub != TransitionPhase::Active {
            target.set_next_cells(if source.get_cached_transition() {
                source.get_cells()
            } else {
                source.get_next_cells()
            });
            target.set_slide_dir(source.get_slide_dir());
            target.set_slide_anim(true);
            target.set_page_slide(source.get_slide_dir() as f32);
            state.hub = TransitionPhase::Active;
        }
    } else {
        if state.hub == TransitionPhase::Active {
            target.set_slide_anim(false);
        }
        set_if_changed!(target, get_cells => set_cells, source.get_cells());
        set_if_changed!(target, get_next_cells => set_next_cells, ModelRc::default());
        if target.get_page_slide().abs() > f32::EPSILON {
            target.set_page_slide(0.0);
        }
        if state.hub == TransitionPhase::Active {
            state.hub = TransitionPhase::Rearm;
        } else {
            target.set_slide_anim(true);
            state.hub = TransitionPhase::Idle;
        }
    }
    {
        let sizing = crt.global::<crate::Sizing>();
        let scene = crate::sizing::Scene::of(
            crt,
            f64::from(sizing.get_screen_width()),
            f64::from(sizing.get_screen_height()),
            true,
        );
        let inputs = scene.inputs();
        let derived = zaparoo_app::sizing::derive(&inputs);
        let g = zaparoo_app::hub::geometry_of_shape(
            &inputs,
            &derived,
            source.get_columns(),
            source.get_rows(),
        );
        target.set_cell_width(g.fit.cell_width as f32);
        target.set_cell_height(g.fit.cell_height as f32);
        target.set_block_offset_x(g.fit.block_offset_x as f32);
        target.set_block_offset_y(g.fit.block_offset_y as f32);
        target.set_grid_y(g.grid_y as f32);
        target.set_grid_height(g.grid_height as f32);
        target.set_label_y(g.label_y as f32);
        target.set_label_height(g.label_height as f32);
    }

    let source = primary.global::<SystemsView>();
    let target = crt.global::<SystemsView>();
    // How the list follows a step is set before the offset it applies to.
    target.set_list_glide(source.get_list_glide());
    target.set_list_step_ms(source.get_list_step_ms());
    target.set_list_scroll_top(source.get_list_scroll_top());
    copy_properties!(source, target;
        get_mode => set_mode,
        get_category => set_category,
        get_count => set_count,
        get_favorites_total => set_favorites_total,
        get_loading => set_loading,
        get_error => set_error,
        get_focus_ready => set_focus_ready,
        get_has_pages_above => set_has_pages_above,
        get_has_pages_below => set_has_pages_below,
        get_label_name => set_label_name,
        get_label_hidden => set_label_hidden,
        get_label_maker => set_label_maker,
        get_label_year => set_label_year,
        get_label_count => set_label_count,
        get_activate_pulse => set_activate_pulse,
        get_release_pulse => set_release_pulse,
        get_current_index => set_current_index,
        get_list_rows => set_list_rows,
        get_list_sel => set_list_sel,
        get_list_view_top => set_list_view_top,
        get_list_visible => set_list_visible,
        get_list_page => set_list_page,
        get_list_total_pages => set_list_total_pages,
        get_has_items_above => set_has_items_above,
        get_has_items_below => set_has_items_below,
        get_detail_title => set_detail_title,
        get_detail_has_cover => set_detail_has_cover,
        get_detail_wordmark => set_detail_wordmark,
        get_detail_rows => set_detail_rows,
    );
    let detail_cover = source.get_detail_cover();
    if !same_image(&target.get_detail_cover(), &detail_cover) {
        target.set_detail_cover(detail_cover);
    }
    {
        // The CRT head fits its own grid shape (already pushed by its
        // scene) inside its own layout band.
        let sizing = crt.global::<crate::Sizing>();
        let scene = crate::sizing::Scene::of(
            crt,
            f64::from(sizing.get_screen_width()),
            f64::from(sizing.get_screen_height()),
            true,
        );
        let inputs = scene.inputs();
        let derived = zaparoo_app::sizing::derive(&inputs);
        let profile = zaparoo_app::layouts::profile(
            zaparoo_app::layouts::ThemeId::current(&inputs),
            zaparoo_app::layouts::View::SystemsGrid,
            &inputs,
        );
        if let zaparoo_app::layouts::Body::Grid { grid, footer } = profile.body {
            let grid_y =
                derived.header_bottom + profile.status.top_margin + profile.status.strip_height;
            let bottom = if derived.tier == zaparoo_app::sizing::Tier::T240 {
                derived.help_bar_height + footer.active_label_height
            } else {
                footer.grid_bottom_margin
            };
            let grid_height = (inputs.screen_height as i32 - grid_y - bottom).max(0);
            let insets = zaparoo_app::paged_grid::Insets {
                left: grid.left_inset,
                right: grid.right_inset,
                top: grid.top_inset,
                bottom: grid.bottom_inset,
                column_gap: grid.column_gap,
                row_gap: grid.row_gap,
            };
            let fit = zaparoo_app::paged_grid::fit(
                target.get_columns(),
                target.get_rows(),
                inputs.screen_width as i32,
                grid_height,
                None,
                false,
                &insets,
            );
            target.set_cell_width(fit.cell_width as f32);
            target.set_cell_height(fit.cell_height as f32);
            target.set_block_offset_x(fit.block_offset_x as f32);
            target.set_block_offset_y(fit.block_offset_y as f32);
            target.set_grid_y(grid_y as f32);
            target.set_grid_height(grid_height as f32);
        }
    }
    let capacity = target.get_columns() * target.get_rows();
    let cached_transition = source.get_cached_transition();
    let strip_transition = source.get_page_slide().abs() > f32::EPSILON;
    let transition_requested = cached_transition || strip_transition;
    if transition_requested {
        if state.systems != TransitionPhase::Active {
            let incoming = if cached_transition {
                source.get_cells()
            } else {
                source.get_next_cells()
            };
            let (next_page, _, _) = project_page(
                &incoming,
                &ModelRc::default(),
                source.get_transition_target_index(),
                capacity,
            );
            target.set_next_cells(next_page.unwrap_or_default());
            set_if_changed!(
                target,
                get_slide_dir => set_slide_dir,
                source.get_slide_dir()
            );
            set_if_changed!(target, get_slide_anim => set_slide_anim, true);
            target.set_page_slide(source.get_slide_dir() as f32);
            state.systems = TransitionPhase::Active;
        }
    } else {
        if state.systems == TransitionPhase::Active {
            target.set_slide_anim(false);
        }
        let (systems, index, chunks) = project_page(
            &source.get_cells(),
            &target.get_cells(),
            source.get_selected_local(),
            capacity,
        );
        if let Some(systems) = systems {
            target.set_cells(systems);
        }
        set_if_changed!(target, get_selected_local => set_selected_local, index);
        set_if_changed!(
            target,
            get_next_cells => set_next_cells,
            ModelRc::default()
        );
        if target.get_page_slide().abs() > f32::EPSILON {
            target.set_page_slide(0.0);
        }
        set_if_changed!(
            target,
            get_page => set_page,
            source.get_page() * i32::try_from(chunks.max(1)).unwrap_or(1)
                + source.get_selected_local().max(0) / capacity.max(1)
        );
        set_if_changed!(
            target,
            get_total_pages => set_total_pages,
            source.get_total_pages() * i32::try_from(chunks.max(1)).unwrap_or(1)
        );
        // The chevrons have to describe the head's own paging, not the
        // primary's. They were copied verbatim by the mirror macro above
        // while the numbers beside them were re-sliced here, so the two
        // halves of one indicator disagreed on this screen.
        let head_page = target.get_page();
        let head_total = target.get_total_pages();
        set_if_changed!(target, get_has_pages_above => set_has_pages_above, head_page > 0);
        set_if_changed!(
            target,
            get_has_pages_below => set_has_pages_below,
            head_page + 1 < head_total
        );
        if state.systems == TransitionPhase::Active {
            state.systems = TransitionPhase::Rearm;
        } else if state.systems == TransitionPhase::Rearm {
            target.set_slide_anim(true);
            state.systems = TransitionPhase::Idle;
        } else {
            set_if_changed!(target, get_slide_anim => set_slide_anim, true);
        }
    }

    let source = primary.global::<crate::SetupModalView>();
    let target = crt.global::<crate::SetupModalView>();
    copy_properties!(source, target;
        get_open => set_open,
        get_kind => set_kind,
        get_picker_page => set_picker_page,
        get_picker_title => set_picker_title,
        get_rows => set_rows,
        get_index => set_index,
        get_picker_rows => set_picker_rows,
        get_picker_first => set_picker_first,
        get_picker_top => set_picker_top,
        get_picker_visible => set_picker_visible,
        get_picker_count => set_picker_count,
        get_picker_sel => set_picker_sel,
        get_picker_checked => set_picker_checked,
        get_picker_toggle => set_picker_toggle,
        get_has_above => set_has_above,
        get_has_below => set_has_below,
        get_activate_pulse => set_activate_pulse,
    );

    let source = primary.global::<SettingsView>();
    let target = crt.global::<SettingsView>();
    copy_properties!(source, target;
        get_page => set_page,
        get_outgoing_page => set_outgoing_page,
        get_outgoing_index => set_outgoing_index,
        get_index => set_index,
        get_cells => set_cells,
        get_activate_pulse => set_activate_pulse,
        get_release_pulse => set_release_pulse,
    );

    // The Controllers page's state; its layout and the found list's top
    // row are the CRT's own, set with the rest of the settings geometry.
    let source = primary.global::<crate::ControllersView>();
    let target = crt.global::<crate::ControllersView>();
    copy_properties!(source, target;
        get_slots => set_slots,
        get_connected => set_connected,
        get_overflow => set_overflow,
        get_can_pair => set_can_pair,
        get_search => set_search,
    );

    // The PIN panel, so the CRT shows it whenever the HDMI screen does.
    let source = primary.global::<crate::PinView>();
    let target = crt.global::<crate::PinView>();
    copy_properties!(source, target;
        get_open => set_open,
        get_page => set_page,
        get_name => set_name,
        get_digits => set_digits,
        get_focus => set_focus,
        get_error => set_error,
        get_error_text => set_error_text,
        get_can_scan => set_can_scan,
        get_setting => set_setting,
        get_first_admin => set_first_admin,
        get_unlocking => set_unlocking,
        get_admins => set_admins,
        get_admin_index => set_admin_index,
    );

    crate::settings::mirror_geometry(primary, crt);

    let source = primary.global::<crate::SearchView>();
    let target = crt.global::<crate::SearchView>();
    // The CRT head is the 240p tier, which has no room for the pane.
    set_if_changed!(target, get_pane_collapsed => set_pane_collapsed, true);
    copy_properties!(source, target;
        get_before => set_before,
        get_at => set_at,
        get_after => set_after,
        get_scope => set_scope,
        get_scope_category => set_scope_category,
        get_system_name => set_system_name,
        get_scope_name => set_scope_name,
        get_filter_text => set_filter_text,
        get_filter_vertical => set_filter_vertical,
        get_filter_values => set_filter_values,
        get_keys => set_keys,
        get_key_rows => set_key_rows,
        get_key_index => set_key_index,
        get_pressed_key => set_pressed_key,
        get_shift_active => set_shift_active,
        get_symbols_active => set_symbols_active,
        get_zone => set_zone,
        get_pane_index => set_pane_index,
        get_pane_top => set_pane_top,
        get_pane_clear => set_pane_clear,
        get_pane_on_clear => set_pane_on_clear,
        get_pane => set_pane,
        get_pane_rows => set_pane_rows,
        get_count_known => set_count_known,
        get_count => set_count,
        get_count_more => set_count_more,
        get_searching => set_searching,
        get_failed => set_failed,
        get_can_search => set_can_search,
        get_key_kind => set_key_kind,
    );

    let source = primary.global::<crate::RenameView>();
    let target = crt.global::<crate::RenameView>();
    copy_properties!(source, target;
        get_purpose => set_purpose,
        get_before => set_before,
        get_at => set_at,
        get_after => set_after,
        get_keys => set_keys,
        get_key_rows => set_key_rows,
        get_key_index => set_key_index,
        get_pressed_key => set_pressed_key,
        get_shift_active => set_shift_active,
        get_shift_locked => set_shift_locked,
        get_symbols_active => set_symbols_active,
        get_can_save => set_can_save,
        get_key_kind => set_key_kind,
    );

    let source = primary.global::<crate::RaLoginView>();
    let target = crt.global::<crate::RaLoginView>();
    copy_properties!(source, target;
        get_before => set_before,
        get_at => set_at,
        get_after => set_after,
        get_keys => set_keys,
        get_key_rows => set_key_rows,
        get_key_index => set_key_index,
        get_pressed_key => set_pressed_key,
        get_shift_active => set_shift_active,
        get_shift_locked => set_shift_locked,
        get_symbols_active => set_symbols_active,
        get_can_submit => set_can_submit,
        get_step => set_step,
        get_status => set_status,
        get_key_kind => set_key_kind,
    );

    mirror_file_browser(primary, crt);
    mirror_credits(primary, crt);
    mirror_hub_items(primary, crt);
    mirror_game_picker(primary, crt);
    mirror_profile_picker(primary, crt);
    mirror_first_start(primary, crt);
    mirror_music(primary, crt);

    let source = primary.global::<GamesView>();
    let target = crt.global::<GamesView>();
    // How the list follows a step is set before the offset it applies to.
    target.set_list_glide(source.get_list_glide());
    target.set_list_step_ms(source.get_list_step_ms());
    target.set_list_scroll_top(source.get_list_scroll_top());
    copy_properties!(source, target;
        get_mode => set_mode,
        get_folder_slide => set_folder_slide,
        get_title => set_title,
        get_search_scope => set_search_scope,
        get_search_category => set_search_category,
        get_title_head => set_title_head,
        get_title_tail => set_title_tail,
        get_options_available => set_options_available,
        get_loading => set_loading,
        get_error => set_error,
        get_count => set_count,
        get_total_items => set_total_items,
        get_total_known => set_total_known,
        get_total_files => set_total_files,
        get_filter_text => set_filter_text,
        get_filter_vertical => set_filter_vertical,
        get_filter_values => set_filter_values,
        get_empty_reason => set_empty_reason,
        get_has_more => set_has_more,
        get_focus_ready => set_focus_ready,
        get_current_index => set_current_index,
        get_has_pages_above => set_has_pages_above,
        get_has_pages_below => set_has_pages_below,
        get_info => set_info,
        get_label_system => set_label_system,
        get_activate_pulse => set_activate_pulse,
        get_release_pulse => set_release_pulse,
        get_rail_visible => set_rail_visible,
        get_rail_letters => set_rail_letters,
        get_rail_index => set_rail_index,
        get_rail_letter => set_rail_letter,
        get_rail_fraction => set_rail_fraction,
        get_list_rows => set_list_rows,
        get_list_sel => set_list_sel,
        get_list_view_top => set_list_view_top,
        get_list_visible => set_list_visible,
        get_list_page => set_list_page,
        get_list_total_pages => set_list_total_pages,
        get_has_items_above => set_has_items_above,
        get_has_items_below => set_has_items_below,
        get_detail_title => set_detail_title,
        get_detail_path => set_detail_path,
        get_detail_has_cover => set_detail_has_cover,
        get_detail_cover_absent => set_detail_cover_absent,
        get_detail_stand_in => set_detail_stand_in,
        get_detail_image_index => set_detail_image_index,
        get_detail_image_count => set_detail_image_count,
        get_detail_image_stepping => set_detail_image_stepping,
        get_detail_placeholder => set_detail_placeholder,
        get_detail_has_placeholder => set_detail_has_placeholder,
        get_detail_rows => set_detail_rows,
        get_detail_loading => set_detail_loading,
        get_rapid_active => set_rapid_active,
    );
    let detail_cover = source.get_detail_cover();
    if !same_image(&target.get_detail_cover(), &detail_cover) {
        target.set_detail_cover(detail_cover);
    }
    {
        // The CRT head fits its own grid shape (already pushed by its
        // scene) inside its own layout band and footer slot.
        let sizing = crt.global::<crate::Sizing>();
        let scene = crate::sizing::Scene::of(
            crt,
            f64::from(sizing.get_screen_width()),
            f64::from(sizing.get_screen_height()),
            true,
        );
        let mode = source.get_mode();
        let g = crate::games::geometry_for(&scene.inputs(), mode);
        let fit = zaparoo_app::paged_grid::fit(
            target.get_columns(),
            target.get_rows(),
            scene.width as i32,
            g.grid_height,
            None,
            false,
            &g.insets,
        );
        target.set_cell_width(fit.cell_width as f32);
        target.set_cell_height(fit.cell_height as f32);
        target.set_block_offset_x(fit.block_offset_x as f32);
        target.set_block_offset_y(fit.block_offset_y as f32);
        target.set_grid_y(g.grid_y as f32);
        target.set_grid_height(g.grid_height as f32);
        target.set_label_y(g.label_y as f32);
        target.set_label_height(g.label_height as f32);
    }
    let capacity = target.get_columns() * target.get_rows();
    let cached_transition = source.get_cached_transition();
    let strip_transition = source.get_page_slide().abs() > f32::EPSILON;
    let transition_requested = cached_transition || strip_transition;
    if transition_requested {
        if state.games != TransitionPhase::Active {
            if source.get_folder_slide() {
                let (outgoing, _, _) = project_page(
                    &source.get_cells(),
                    &target.get_cells(),
                    source.get_folder_from_index(),
                    capacity,
                );
                if let Some(outgoing) = outgoing {
                    target.set_cells(outgoing);
                }
                target.set_selected_local(-1);
            }
            let incoming = if cached_transition {
                source.get_cells()
            } else {
                source.get_next_cells()
            };
            let (next_page, _, _) = project_page(
                &incoming,
                &ModelRc::default(),
                source.get_transition_target_index(),
                capacity,
            );
            target.set_next_cells(next_page.unwrap_or_default());
            set_if_changed!(
                target,
                get_slide_dir => set_slide_dir,
                source.get_slide_dir()
            );
            set_if_changed!(target, get_slide_anim => set_slide_anim, true);
            target.set_page_slide(source.get_slide_dir() as f32);
            state.games = TransitionPhase::Active;
        }
    } else {
        if state.games == TransitionPhase::Active {
            target.set_slide_anim(false);
        }
        let (games, index, chunks) = project_page(
            &source.get_cells(),
            &target.get_cells(),
            source.get_selected_local(),
            capacity,
        );
        if let Some(games) = games {
            target.set_cells(games);
        }
        set_if_changed!(target, get_selected_local => set_selected_local, index);
        set_if_changed!(
            target,
            get_next_cells => set_next_cells,
            ModelRc::default()
        );
        if target.get_page_slide().abs() > f32::EPSILON {
            target.set_page_slide(0.0);
        }
        set_if_changed!(
            target,
            get_page => set_page,
            source.get_page() * i32::try_from(chunks.max(1)).unwrap_or(1)
                + source.get_selected_local().max(0) / capacity.max(1)
        );
        set_if_changed!(
            target,
            get_total_pages => set_total_pages,
            source.get_total_pages() * i32::try_from(chunks.max(1)).unwrap_or(1)
        );
        // As above: the head's chevrons follow the head's own paging.
        let head_page = target.get_page();
        let head_total = target.get_total_pages();
        set_if_changed!(target, get_has_pages_above => set_has_pages_above, head_page > 0);
        set_if_changed!(
            target,
            get_has_pages_below => set_has_pages_below,
            head_page + 1 < head_total
        );
        if state.games == TransitionPhase::Active {
            state.games = TransitionPhase::Rearm;
        } else if state.games == TransitionPhase::Rearm {
            target.set_slide_anim(true);
            state.games = TransitionPhase::Idle;
        } else {
            set_if_changed!(target, get_slide_anim => set_slide_anim, true);
        }
    }

    let source = primary.global::<crate::PressFeedback>();
    let target = crt.global::<crate::PressFeedback>();
    let index = match source.get_owner() {
        crate::PressOwner::Hub => crt.global::<HubView>().get_selected_local(),
        crate::PressOwner::Systems => crt.global::<SystemsView>().get_selected_local(),
        crate::PressOwner::Games => crt.global::<GamesView>().get_selected_local(),
        _ => source.get_index(),
    };
    set_if_changed!(target, get_index => set_index, index);
    copy_properties!(source, target; get_owner => set_owner);

    let source = primary.global::<crate::AboutView>();
    let target = crt.global::<crate::AboutView>();
    copy_properties!(source, target;
        get_version => set_version,
        get_commit => set_commit,
        get_channel => set_channel,
        get_build_date => set_build_date,
        get_scroll_milli => set_scroll_milli,
    );

    let source = primary.global::<crate::UpdateView>();
    let target = crt.global::<crate::UpdateView>();
    copy_properties!(source, target;
        get_page => set_page,
        get_version => set_version,
        get_available => set_available,
        get_status_kind => set_status_kind,
        get_status_arg => set_status_arg,
        get_progress_bp => set_progress_bp,
        get_progress_decimals => set_progress_decimals,
        get_progress_known => set_progress_known,
        get_outcome => set_outcome,
        get_error => set_error,
        get_error_arg => set_error_arg,
        get_counts => set_counts,
        get_linux_phase => set_linux_phase,
        get_linux_current_version => set_linux_current_version,
        get_linux_new_version => set_linux_new_version,
        get_linux_failed => set_linux_failed,
        get_membership => set_membership,
        get_membership_index => set_membership_index,
        get_transition => set_transition,
        get_buttons => set_buttons,
        get_button_focus => set_button_focus,
        get_countdown_secs => set_countdown_secs,
        get_rows => set_rows,
        get_filter => set_filter,
        get_filter_focus => set_filter_focus,
        get_filter_visible => set_filter_visible,
        get_filter_focused => set_filter_focused,
        get_focused_row => set_focused_row,
        get_row_count => set_row_count,
        get_database_count => set_database_count,
        get_details_counts => set_details_counts,
        get_info_open => set_info_open,
        get_info_row => set_info_row,
        get_info_databases => set_info_databases,
        get_help => set_help,
        get_allows_screensaver => set_allows_screensaver,
    );

    let source = primary.global::<GameEditView>();
    let target = crt.global::<GameEditView>();
    copy_properties!(source, target;
        get_page => set_page,
        get_item => set_item,
        get_rows => set_rows,
        get_index => set_index,
        get_waiting => set_waiting,
        get_saving => set_saving,
        get_qr_modules => set_qr_modules,
    );
    let code = source.get_qr();
    if !same_image(&target.get_qr(), &code) {
        target.set_qr(code);
    }

    let source = primary.global::<GameInfoView>();
    let target = crt.global::<GameInfoView>();
    copy_properties!(source, target;
        get_modal_open => set_modal_open,
        get_modal_name => set_modal_name,
        get_modal_system => set_modal_system,
        get_modal_path => set_modal_path,
        get_info_rows => set_info_rows,
        get_scroll_snap => set_scroll_snap,
        get_image_kind => set_image_kind,
        get_focus => set_focus,
        get_image_stop => set_image_stop,
        get_manual_stop => set_manual_stop,
        get_edit_stop => set_edit_stop,
        get_description_stop => set_description_stop,
        get_values_open => set_values_open,
        get_values_kind => set_values_kind,
        get_values => set_values,
        get_values_index => set_values_index,
        get_viewer_open => set_viewer_open,
        get_viewer_has_image => set_viewer_has_image,
        get_viewer_absent => set_viewer_absent,
        get_loading => set_loading,
        get_failed => set_failed,
        get_media_missing => set_media_missing,
        get_image_index => set_image_index,
        get_image_count => set_image_count,
        get_scroll_position => set_scroll_position,
        get_modal_description => set_modal_description,
        get_modal_has_cover => set_modal_has_cover,
        get_modal_cover_absent => set_modal_cover_absent,
        get_has_manual => set_has_manual,
        get_manual_state => set_manual_state,
        get_manual_has_image => set_manual_has_image,
        get_manual_page => set_manual_page,
        get_manual_pages => set_manual_pages,
        get_manual_fit => set_manual_fit,
        get_manual_scroll => set_manual_scroll,
    );
    let modal_cover = source.get_modal_cover();
    if !same_image(&target.get_modal_cover(), &modal_cover) {
        target.set_modal_cover(modal_cover);
    }
    let manual_image = source.get_manual_image();
    if !same_image(&target.get_manual_image(), &manual_image) {
        target.set_manual_image(manual_image);
    }
    let viewer_image = source.get_viewer_image();
    if !same_image(&target.get_viewer_image(), &viewer_image) {
        target.set_viewer_image(viewer_image);
    }

    let source = primary.global::<CoreUiView>();
    let target = crt.global::<CoreUiView>();
    copy_properties!(source, target;
        get_kind => set_kind,
        get_title => set_title,
        get_rows => set_rows,
        get_index => set_index,
        get_dismissible => set_dismissible,
        get_has_art => set_has_art,
        get_has_cover => set_has_cover,
        get_cover_absent => set_cover_absent,
        get_stand_in => set_stand_in,
        get_seconds_left => set_seconds_left,
        get_download_stage => set_download_stage,
        get_download_name => set_download_name,
        get_download_done => set_download_done,
        get_download_total => set_download_total,
        get_download_percent => set_download_percent,
    );
    let core_cover = source.get_cover();
    if !same_image(&target.get_cover(), &core_cover) {
        target.set_cover(core_cover);
    }

    let source = primary.global::<Overlays>();
    let target = crt.global::<Overlays>();
    copy_properties!(source, target;
        get_context_open => set_context_open,
        get_context_entries => set_context_entries,
        get_context_index => set_context_index,
        get_context_step_ms => set_context_step_ms,
        get_context_page => set_context_page,
        get_context_anchor_x => set_context_anchor_x,
        get_context_anchor_y => set_context_anchor_y,
        get_context_anchor_w => set_context_anchor_w,
        get_context_anchor_h => set_context_anchor_h,
        get_list_open => set_list_open,
        get_launcher_saving => set_launcher_saving,
        get_launcher_saving_visible => set_launcher_saving_visible,
        get_list_title => set_list_title,
        get_list_entries => set_list_entries,
        get_list_index => set_list_index,
        get_letter_open => set_letter_open,
        get_letter_buckets => set_letter_buckets,
        get_letter_index => set_letter_index,
        get_letter_state => set_letter_state,
        get_card_write_open => set_card_write_open,
        get_card_write_key => set_card_write_key,
        get_qr_open => set_qr_open,
        get_qr_documentation => set_qr_documentation,
        get_qr_modules => set_qr_modules,
        get_dialog_open => set_dialog_open,
        get_dialog_kind => set_dialog_kind,
        get_dialog_error => set_dialog_error,
        get_dialog_detail => set_dialog_detail,
        get_dialog_arg => set_dialog_arg,
        get_dialog_buttons => set_dialog_buttons,
        get_dialog_focus => set_dialog_focus,
        get_launcher_prefs_open => set_launcher_prefs_open,
        get_launcher_prefs_page => set_launcher_prefs_page,
        get_launcher_prefs_rows => set_launcher_prefs_rows,
        get_launcher_prefs_index => set_launcher_prefs_index,
        get_launcher_prefs_moving => set_launcher_prefs_moving,
        get_launcher_prefs_entry => set_launcher_prefs_entry,
        get_crt_calibration_open => set_crt_calibration_open,
        get_crt_h_offset => set_crt_h_offset,
        get_crt_v_offset => set_crt_v_offset,
        get_crt_h_size => set_crt_h_size,
        get_crt_margin_h => set_crt_margin_h,
        get_crt_margin_v => set_crt_margin_v,
        get_crt_adjust => set_crt_adjust,
    );
    let qr_image = source.get_qr_image();
    if !same_image(&target.get_qr_image(), &qr_image) {
        target.set_qr_image(qr_image);
    }
}

#[cfg(test)]
pub fn sync(primary: &App, crt: &App) {
    sync_with_state(primary, crt, &mut SyncState::default());
}

pub struct Runtime {
    _mirror: App,
    _timer: slint::Timer,
}

impl Runtime {
    pub fn start(primary: &App, mirror: App) -> Result<Self, slint::PlatformError> {
        let mut state = SyncState::default();
        sync_with_state(primary, &mirror, &mut state);
        mirror.show()?;

        let primary = primary.as_weak();
        let mirror_weak = mirror.as_weak();
        let timer = slint::Timer::default();
        timer.start(
            slint::TimerMode::Repeated,
            std::time::Duration::from_millis(16),
            move || {
                if let (Some(primary), Some(mirror)) = (primary.upgrade(), mirror_weak.upgrade()) {
                    sync_with_state(&primary, &mirror, &mut state);
                }
            },
        );

        Ok(Self {
            _mirror: mirror,
            _timer: timer,
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::Theme;
    use slint::platform::software_renderer::{MinimalSoftwareWindow, RepaintBufferType};
    use slint::platform::{Platform, WindowAdapter};
    use slint::{Model, ModelRc, SharedString, VecModel};
    use std::rc::Rc;

    struct TestPlatform;

    impl Platform for TestPlatform {
        fn create_window_adapter(&self) -> Result<Rc<dyn WindowAdapter>, slint::PlatformError> {
            Ok(MinimalSoftwareWindow::new(RepaintBufferType::NewBuffer))
        }

        fn duration_since_start(&self) -> std::time::Duration {
            std::time::Duration::ZERO
        }
    }

    #[test]
    fn typed_defaults_and_dialog_state_survive_mirroring() -> Result<(), slint::PlatformError> {
        assert!(slint::platform::set_platform(Box::new(TestPlatform)).is_ok());
        let primary = App::new()?;
        let crt = App::new()?;
        assert_eq!(
            primary.global::<Shell>().get_active_screen(),
            crate::Screen::Hub
        );
        assert_eq!(
            primary.global::<SettingsView>().get_page(),
            crate::SettingsPage::Root
        );
        assert_eq!(
            primary.global::<SettingsView>().get_outgoing_page(),
            crate::SettingsPage::Root
        );
        assert_eq!(
            primary.global::<GamesView>().get_mode(),
            crate::GamesMode::Browse
        );
        assert_eq!(
            primary.global::<SystemsView>().get_mode(),
            crate::SystemsMode::Category
        );
        assert_eq!(
            primary.global::<crate::PressFeedback>().get_owner(),
            crate::PressOwner::None
        );
        assert_eq!(
            primary.global::<Overlays>().get_dialog_kind(),
            crate::DialogKind::None
        );
        let mut persisted = zaparoo_core::persist::PersistedState::default();
        persisted.settings.orientation = "future-orientation".into();
        persisted.settings.crt_video_standard = "future-standard".into();
        crate::seed_display_globals(
            &primary,
            &persisted,
            false,
            false,
            (960, 540),
            zaparoo_app::motion_test::Disabled::default(),
            true,
        );
        assert_eq!(
            primary.global::<Shell>().get_orientation(),
            crate::Orientation::Horizontal
        );
        assert_eq!(
            primary.global::<Shell>().get_crt_standard(),
            crate::VideoStandard::Ntsc
        );
        assert_eq!(persisted.settings.orientation, "future-orientation");
        assert_eq!(persisted.settings.crt_video_standard, "future-standard");
        let source = primary.global::<Overlays>();
        source.set_dialog_open(true);
        source.set_dialog_kind(crate::DialogKind::ActionError);
        source.set_dialog_error(crate::ErrorKind::CardWrite);
        source.set_dialog_arg("retry-payload".into());
        source.set_dialog_buttons(ModelRc::new(VecModel::from(vec![
            crate::DialogButton::Retry,
        ])));
        let mut state = SyncState::default();
        sync_with_state(&primary, &crt, &mut state);
        assert_eq!(state.layout_screen, Some(crate::Screen::Hub));
        let target = crt.global::<Overlays>();
        assert_eq!(target.get_dialog_kind(), crate::DialogKind::ActionError);
        assert_eq!(target.get_dialog_error(), crate::ErrorKind::CardWrite);
        assert_eq!(target.get_dialog_arg(), "retry-payload");
        assert_eq!(
            target.get_dialog_buttons().row_data(0),
            Some(crate::DialogButton::Retry)
        );
        primary
            .global::<crate::RenameView>()
            .set_purpose(crate::RenamePurpose::GameYear);
        source.set_dialog_kind(crate::DialogKind::Notice);
        source.set_dialog_buttons(ModelRc::new(VecModel::from(vec![
            crate::DialogButton::IUnderstand,
        ])));
        sync_with_state(&primary, &crt, &mut state);
        assert_eq!(
            crt.global::<crate::RenameView>().get_purpose(),
            crate::RenamePurpose::GameYear,
            "the keyboard names the same field on both heads"
        );
        assert_eq!(target.get_dialog_kind(), crate::DialogKind::Notice);
        assert_eq!(
            target.get_dialog_buttons().row_data(0),
            Some(crate::DialogButton::IUnderstand)
        );
        Ok(())
    }

    #[test]
    fn hub_pages_preserve_crt_source_for_cached_and_live_transitions(
    ) -> Result<(), slint::PlatformError> {
        assert!(slint::platform::set_platform(Box::new(TestPlatform)).is_ok());
        let primary = App::new()?;
        let crt = App::new()?;
        primary.global::<crate::Sizing>().set_screen_width(960.0);
        primary.global::<crate::Sizing>().set_screen_height(540.0);
        crt.global::<crate::Sizing>().set_screen_width(352.0);
        crt.global::<crate::Sizing>().set_screen_height(240.0);
        let source = primary.global::<HubView>();
        let target = crt.global::<HubView>();
        source.set_columns(3);
        source.set_rows(2);
        source.set_cell_width(200.0);
        let cells = |name: &str| {
            ModelRc::new(VecModel::from(vec![
                GridCell {
                    name: name.into(),
                    ..Default::default()
                };
                6
            ]))
        };
        for cached in [false, true] {
            let old = cells("Old");
            let incoming = cells("New");
            let mut state = SyncState::default();
            source.set_cells(old.clone());
            source.set_page(0);
            sync_with_state(&primary, &crt, &mut state);
            source.set_page(1);
            source.set_slide_dir(-1);
            source.set_transition_target_index(2);
            if cached {
                source.set_cells(incoming.clone());
                source.set_cached_transition(true);
            } else {
                source.set_next_cells(incoming.clone());
                source.set_page_slide(-1.0);
            }
            sync_with_state(&primary, &crt, &mut state);
            assert_eq!(target.get_cells(), old);
            assert_eq!(target.get_next_cells(), incoming);
            assert!((target.get_page_slide() + 1.0).abs() < f32::EPSILON);
            assert_eq!(target.get_transition_target_index(), 2);
            assert!(target.get_cell_width() < source.get_cell_width());
            sync_with_state(&primary, &crt, &mut state);
            assert_eq!(target.get_cells(), old, "mirror ticks cannot commit midway");
            source.set_cached_transition(false);
            source.set_page_slide(0.0);
            source.set_cells(incoming.clone());
            source.set_selected_local(2);
            sync_with_state(&primary, &crt, &mut state);
            assert_eq!(target.get_cells(), incoming);
            assert_eq!(target.get_selected_local(), 2);
            assert_eq!(target.get_next_cells().row_count(), 0);
            assert!(target.get_page_slide().abs() < f32::EPSILON);
            assert!(!target.get_slide_anim());
            sync_with_state(&primary, &crt, &mut state);
            assert!(target.get_slide_anim());
        }
        Ok(())
    }

    #[test]
    fn accepted_crt_margins_reach_the_crt_head() -> Result<(), slint::PlatformError> {
        assert!(slint::platform::set_platform(Box::new(TestPlatform)).is_ok());
        let primary = App::new()?;
        let crt = App::new()?;
        let sizing = crt.global::<crate::Sizing>();
        let margins = || (sizing.get_crt_margin_h(), sizing.get_crt_margin_v());
        // The page's own values are a preview.
        primary.global::<Overlays>().set_crt_margin_h(4);
        sync(&primary, &crt);
        assert_eq!(margins(), (0, 0));
        crate::sizing::set_crt_margins(&primary, zaparoo_core::config::CrtMargins::new(4, -3));
        sync(&primary, &crt);
        assert_eq!(margins(), (4, -3));
        Ok(())
    }

    #[test]
    fn the_crt_follows_the_grid_tile_size_with_its_own_shapes() -> Result<(), slint::PlatformError>
    {
        use crate::TileSize;
        assert!(slint::platform::set_platform(Box::new(TestPlatform)).is_ok());
        let primary = App::new()?;
        let crt = App::new()?;
        crt.global::<crate::Sizing>().set_screen_width(320.0);
        crt.global::<crate::Sizing>().set_screen_height(216.0);
        crate::sizing::apply_scene(&crt, crate::sizing::Scene::of(&crt, 320.0, 216.0, true));
        for (size, systems, games) in [
            (TileSize::Small, (4, 4), (5, 2)),
            (TileSize::Large, (2, 2), (3, 1)),
            (TileSize::Medium, (3, 3), (3, 2)),
        ] {
            primary.global::<crate::Sizing>().set_grid_tile_size(size);
            sync_with_state(&primary, &crt, &mut SyncState::default());
            let view = crt.global::<SystemsView>();
            assert_eq!((view.get_columns(), view.get_rows()), systems, "{size:?}");
            let view = crt.global::<GamesView>();
            assert_eq!((view.get_columns(), view.get_rows()), games, "{size:?}");
        }
        Ok(())
    }

    #[test]
    fn every_hub_page_shape_fits_the_crt() -> Result<(), slint::PlatformError> {
        assert!(slint::platform::set_platform(Box::new(TestPlatform)).is_ok());
        let primary = App::new()?;
        let crt = App::new()?;
        crt.global::<crate::Sizing>().set_screen_width(320.0);
        crt.global::<crate::Sizing>().set_screen_height(216.0);
        crate::sizing::apply_scene(&crt, crate::sizing::Scene::of(&crt, 320.0, 216.0, true));
        let source = primary.global::<HubView>();
        let target = crt.global::<HubView>();
        let sizing = crt.global::<crate::Sizing>();
        // The HDMI head's small, medium and large pages.
        for (columns, rows) in [(9, 4), (7, 3), (5, 2)] {
            source.set_columns(columns);
            source.set_rows(rows);
            sync_with_state(&primary, &crt, &mut SyncState::default());
            let at = format!("{columns}x{rows}");
            assert_eq!((target.get_columns(), target.get_rows()), (columns, rows));
            assert!(target.get_cell_width() >= 24.0, "{at}");
            assert!(target.get_cell_height() >= 24.0, "{at}");
            let right = sizing.get_hub_grid_side_inset()
                + target.get_block_offset_x()
                + columns as f32 * target.get_cell_width()
                + (columns - 1) as f32 * sizing.get_hub_grid_column_gap();
            assert!(right <= 320.0, "{at} runs off the side");
            let bottom = target.get_grid_y()
                + sizing.get_hub_grid_top_inset()
                + target.get_block_offset_y()
                + rows as f32 * target.get_cell_height()
                + (rows - 1) as f32 * sizing.get_hub_grid_row_gap();
            assert!(bottom <= target.get_label_y(), "{at} runs into the caption");
        }
        Ok(())
    }

    /// Rotation turns both heads: the CRT's rows then fit the list's part of
    /// its card, above or beside the detail pane, with the focused one among
    /// them.
    #[test]
    fn a_rotated_crt_keeps_add_items_focus_in_view() -> Result<(), slint::PlatformError> {
        use crate::{HubItemsView, Layout, Orientation, PaneSide, Shell};
        assert!(slint::platform::set_platform(Box::new(TestPlatform)).is_ok());
        for side in [PaneSide::Below, PaneSide::Right, PaneSide::Left] {
            let primary = App::new()?;
            let crt = App::new()?;
            for app in [&primary, &crt] {
                app.global::<Shell>().set_orientation(Orientation::Cw);
                app.global::<Shell>().set_detail_pane_side(side);
            }
            let sizing = crt.global::<crate::Sizing>();
            sizing.set_swap_axes(true);
            sizing.set_screen_width(216.0);
            sizing.set_screen_height(320.0);
            crate::sizing::apply_scene(&crt, crate::sizing::Scene::of(&crt, 216.0, 320.0, true));
            let source = primary.global::<HubItemsView>();
            let cells: Vec<GridCell> = (0..30)
                .map(|index| GridCell {
                    name: index.to_string().into(),
                    ..GridCell::default()
                })
                .collect();
            source.set_list_rows(ModelRc::new(VecModel::from(cells)));
            source.set_list_sel(17);
            mirror_hub_items(&primary, &crt);

            let target = crt.global::<HubItemsView>();
            let layout = crt.global::<Layout>();
            let stacked = side == PaneSide::Below;
            assert_eq!(layout.get_list_vertical(), stacked, "{side:?}");
            let share = if stacked {
                layout.get_list_share() as f32
                    / (layout.get_list_share() + layout.get_detail_share()) as f32
            } else {
                1.0
            };
            let list = target.get_list_height() * share;
            let rows = target.get_list_rows();
            let selected = usize::try_from(target.get_list_sel()).unwrap_or(usize::MAX);
            assert_eq!(
                rows.row_data(selected).map(|row| row.name),
                Some("17".into()),
                "{side:?}"
            );
            let bottom = (selected + 1) as f32 * target.get_list_row_height();
            assert!(
                bottom <= list,
                "{side:?}: row 17 ends at {bottom} of {list}"
            );
        }
        Ok(())
    }

    #[test]
    fn settings_routes_keep_outgoing_rows_and_fit_each_output() -> Result<(), slint::PlatformError>
    {
        assert!(slint::platform::set_platform(Box::new(TestPlatform)).is_ok());
        let primary = App::new()?;
        let crt = App::new()?;
        primary.global::<crate::Sizing>().set_screen_width(960.0);
        primary.global::<crate::Sizing>().set_screen_height(540.0);
        crt.global::<crate::Sizing>().set_screen_width(352.0);
        crt.global::<crate::Sizing>().set_screen_height(240.0);
        let view = primary.global::<SettingsView>();
        view.set_page(crate::SettingsPage::About);
        view.set_rows(ModelRc::new(VecModel::from(vec![crate::SettingsRow {
            kind: crate::RowKind::Field,
            id: "aboutLicense".into(),
            height: 100.0,
            ..Default::default()
        }])));
        crate::settings::capture_outgoing(&primary);
        primary
            .global::<Shell>()
            .set_active_screen(crate::Screen::Settings);
        crate::router::transition_settings_page(&primary, -1, |_| {});
        let mut state = SyncState::default();
        sync_with_state(&primary, &crt, &mut state);
        let target = crt.global::<SettingsView>();
        assert_eq!(target.get_outgoing_page(), crate::SettingsPage::About);
        assert!(target
            .get_outgoing_rows()
            .row_data(0)
            .is_some_and(|row| row.id.as_str() == "aboutLicense"
                && row.height > 0.0
                && row.height < 100.0));
        assert!(target.get_rows_height() > 0.0 && target.get_rows_height() < 240.0);
        assert!(target.get_cell_width() > 0.0 && target.get_cell_width() < 352.0);
        assert!(!crt.global::<Shell>().get_transitioning());
        assert_eq!(
            crt.global::<Shell>().get_active_screen(),
            crate::Screen::Settings
        );
        let rows = target.get_rows();
        sync_with_state(&primary, &crt, &mut state);
        assert_eq!(target.get_rows(), rows);
        Ok(())
    }

    #[test]
    #[allow(
        clippy::too_many_lines,
        reason = "one platform-owning integration test covers idle identity plus Systems/Games transition lifecycles"
    )]
    fn copies_view_state_but_preserves_crt_geometry() -> Result<(), slint::PlatformError> {
        assert!(slint::platform::set_platform(Box::new(TestPlatform)).is_ok());
        let primary = App::new()?;
        let crt = App::new()?;

        primary
            .global::<Shell>()
            .set_active_screen(crate::Screen::Games);
        primary.global::<GamesView>().set_selected_local(4);
        primary.global::<GamesView>().set_columns(7);
        primary
            .global::<GamesView>()
            .set_cells(ModelRc::new(VecModel::from(
                (0..5)
                    .map(|i| GridCell {
                        name: SharedString::from(format!("Game {i}")),
                        ..GridCell::default()
                    })
                    .collect::<Vec<_>>(),
            )));
        primary.global::<GamesView>().set_list_glide(false);
        primary.global::<GamesView>().set_list_step_ms(81);
        primary.global::<SystemsView>().set_list_step_ms(112);
        crt.global::<GamesView>().set_columns(4);
        crt.global::<GamesView>().set_rows(1);
        crt.global::<Theme>().set_crt(true);

        sync(&primary, &crt);

        assert!(!crt.global::<GamesView>().get_list_glide());
        assert_eq!(crt.global::<GamesView>().get_list_step_ms(), 81);
        assert!(crt.global::<SystemsView>().get_list_glide());
        assert_eq!(crt.global::<SystemsView>().get_list_step_ms(), 112);

        assert_eq!(
            crt.global::<Shell>().get_active_screen(),
            crate::Screen::Games
        );
        assert_eq!(crt.global::<GamesView>().get_selected_local(), 0);
        assert_eq!(crt.global::<GamesView>().get_columns(), 4);
        assert!(crt.global::<Theme>().get_crt());
        assert_eq!(
            crt.global::<GamesView>()
                .get_cells()
                .row_data(0)
                .map(|game| game.name.to_string()),
            Some("Game 4".to_string())
        );

        let projected = crt.global::<GamesView>().get_cells();
        sync(&primary, &crt);
        assert_eq!(
            crt.global::<GamesView>().get_cells(),
            projected,
            "unchanged synchronization must preserve projected model identity"
        );

        let mut state = SyncState::default();

        // Both heads preserve source during pending work and commit the ready
        // route on the next synchronization, without a second animation gate.
        let shell = primary.global::<Shell>();
        shell.set_transitioning(true);
        shell.set_active_screen(crate::Screen::Games);
        sync_with_state(&primary, &crt, &mut state);
        assert_eq!(
            crt.global::<Shell>().get_active_screen(),
            crate::Screen::Games
        );
        assert!(crt.global::<Shell>().get_transitioning());
        shell.set_active_screen(crate::Screen::Systems);
        shell.set_transitioning(false);
        sync_with_state(&primary, &crt, &mut state);
        assert_eq!(
            crt.global::<Shell>().get_active_screen(),
            crate::Screen::Systems
        );
        assert!(!crt.global::<Shell>().get_transitioning());

        // Cached HDMI grid motion must not force a CRT cut. The CRT keeps
        // its current page, stages the destination at its own four-item
        // capacity, animates, then commits the exact selected system.
        crt.global::<SystemsView>().set_columns(2);
        crt.global::<SystemsView>().set_rows(2);
        crt.global::<SystemsView>()
            .set_cells(ModelRc::new(VecModel::from(
                (0..4)
                    .map(|i| GridCell {
                        name: SharedString::from(format!("Old {i}")),
                        ..GridCell::default()
                    })
                    .collect::<Vec<_>>(),
            )));
        primary
            .global::<SystemsView>()
            .set_cells(ModelRc::new(VecModel::from(
                (0..8)
                    .map(|i| GridCell {
                        name: SharedString::from(format!("New {i}")),
                        ..GridCell::default()
                    })
                    .collect::<Vec<_>>(),
            )));
        primary.global::<SystemsView>().set_selected_local(6);
        primary
            .global::<SystemsView>()
            .set_transition_target_index(6);
        primary.global::<SystemsView>().set_page(1);
        primary.global::<SystemsView>().set_total_pages(2);
        primary.global::<SystemsView>().set_slide_dir(-1);
        primary.global::<SystemsView>().set_cached_transition(true);

        sync_with_state(&primary, &crt, &mut state);
        assert_eq!(
            crt.global::<SystemsView>()
                .get_cells()
                .row_data(0)
                .map(|system| system.name.to_string()),
            Some("Old 0".to_string())
        );
        assert_eq!(
            crt.global::<SystemsView>()
                .get_next_cells()
                .row_data(2)
                .map(|system| system.name.to_string()),
            Some("New 6".to_string())
        );
        assert!((crt.global::<SystemsView>().get_page_slide() + 1.0).abs() < f32::EPSILON);
        assert!(crt.global::<SystemsView>().get_slide_anim());

        primary.global::<SystemsView>().set_cached_transition(false);
        sync_with_state(&primary, &crt, &mut state);
        assert_eq!(
            crt.global::<SystemsView>()
                .get_cells()
                .row_data(2)
                .map(|system| system.name.to_string()),
            Some("New 6".to_string())
        );
        assert_eq!(crt.global::<SystemsView>().get_selected_local(), 2);
        assert!(crt.global::<SystemsView>().get_page_slide().abs() < f32::EPSILON);
        assert_eq!(crt.global::<SystemsView>().get_next_cells().row_count(), 0);
        assert!(!crt.global::<SystemsView>().get_slide_anim());
        sync_with_state(&primary, &crt, &mut state);
        assert!(crt.global::<SystemsView>().get_slide_anim());

        // Games use the same cached-HDMI/native-CRT split. CRT still
        // chooses the destination chunk and focus from the router's
        // explicit incoming index.
        crt.global::<GamesView>().set_columns(2);
        crt.global::<GamesView>().set_rows(2);
        crt.global::<GamesView>()
            .set_cells(ModelRc::new(VecModel::from(
                (0..4)
                    .map(|i| GridCell {
                        name: SharedString::from(format!("Old {i}")),
                        ..GridCell::default()
                    })
                    .collect::<Vec<_>>(),
            )));
        let incoming_games = ModelRc::new(VecModel::from(
            (0..8)
                .map(|i| GridCell {
                    name: SharedString::from(format!("New {i}")),
                    ..GridCell::default()
                })
                .collect::<Vec<_>>(),
        ));
        primary
            .global::<GamesView>()
            .set_cells(incoming_games.clone());
        primary.global::<GamesView>().set_selected_local(6);
        primary.global::<GamesView>().set_transition_target_index(6);
        primary.global::<GamesView>().set_slide_dir(1);
        primary.global::<GamesView>().set_cached_transition(true);

        sync_with_state(&primary, &crt, &mut state);
        assert_eq!(
            crt.global::<GamesView>()
                .get_cells()
                .row_data(0)
                .map(|game| game.name.to_string()),
            Some("Old 0".to_string())
        );
        assert_eq!(
            crt.global::<GamesView>()
                .get_next_cells()
                .row_data(2)
                .map(|game| game.name.to_string()),
            Some("New 6".to_string())
        );
        assert!((crt.global::<GamesView>().get_page_slide() - 1.0).abs() < f32::EPSILON);
        assert!(crt.global::<GamesView>().get_slide_anim());

        primary.global::<GamesView>().set_cells(incoming_games);
        primary.global::<GamesView>().set_page(1);
        primary.global::<GamesView>().set_total_pages(2);
        primary.global::<GamesView>().set_cached_transition(false);
        sync_with_state(&primary, &crt, &mut state);
        assert_eq!(
            crt.global::<GamesView>()
                .get_cells()
                .row_data(2)
                .map(|game| game.name.to_string()),
            Some("New 6".to_string())
        );
        assert_eq!(crt.global::<GamesView>().get_selected_local(), 2);
        assert!(!crt.global::<GamesView>().get_slide_anim());
        sync_with_state(&primary, &crt, &mut state);
        assert!(crt.global::<GamesView>().get_slide_anim());

        Ok(())
    }
}
