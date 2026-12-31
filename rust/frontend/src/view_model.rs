//! Avoid resetting delegates when a render republishes unchanged rows.

use slint::{Model, ModelRc, VecModel};

pub fn publish<T: Clone + PartialEq + 'static>(
    current: &ModelRc<T>,
    rows: Vec<T>,
    set: impl FnOnce(ModelRc<T>),
) {
    publish_by(current, rows, PartialEq::eq, set);
}

/// Returns the cells whose cover landed in place (see `landed`).
pub fn publish_cells(
    current: &ModelRc<crate::GridCell>,
    rows: Vec<crate::GridCell>,
    set: impl FnOnce(ModelRc<crate::GridCell>),
) -> Vec<usize> {
    let mut covers = Vec::new();
    publish_keyed_with(current, rows, same_cell, same_slot, set, |i, old, new| {
        if landed(old, new) {
            covers.push(i);
        }
    });
    covers
}

/// The tile kept its slot and its art from Core, or that art's colour,
/// arrived: what fades in where it is on screen. Art already there when a
/// tile appears does not, nor do built-in logos.
fn landed(old: &crate::GridCell, new: &crate::GridCell) -> bool {
    new.fetched
        && same_slot(old, new)
        && ((!old.has_cover && new.has_cover)
            || (!old.has_placeholder && new.has_placeholder && !new.has_cover))
}

/// Whether two cells are the same slot of the same page, so a cell whose
/// art finished loading updates in place instead of resetting the grid
/// and cancelling the focus zoom.
fn same_slot(left: &crate::GridCell, right: &crate::GridCell) -> bool {
    left.label_key == right.label_key && left.name == right.name && left.is_empty == right.is_empty
}

/// The Hub's board, where a slot is a position the user arranges rather
/// than a window onto a page of results.
///
/// Two entries trading places is the same board, mutated, so the cells
/// have to update in place: replacing the model rebuilds every delegate,
/// and a delegate created at rest has nothing to animate from, which is
/// why a Move swap put the neighbour straight into its new spot instead of
/// sliding it there. `same_slot` cannot serve here because a swap changes
/// both names by definition, which is exactly the case it treats as a
/// different list.
///
/// Returns the cells whose cover landed in place, as `publish_cells` does;
/// an entry swapped into a slot is not one.
pub fn publish_hub_cells(
    current: &ModelRc<crate::GridCell>,
    rows: Vec<crate::GridCell>,
    set: impl FnOnce(ModelRc<crate::GridCell>),
) -> Vec<usize> {
    let mut covers = Vec::new();
    publish_keyed_with(
        current,
        rows,
        same_cell,
        |left, right| left.is_empty == right.is_empty,
        set,
        |i, old, new| {
            if landed(old, new) {
                covers.push(i);
            }
        },
    );
    covers
}

pub fn same_image(left: &slint::Image, right: &slint::Image) -> bool {
    left == right || (left.size().width == 0 && right.size().width == 0)
}

pub fn same_cell(left: &crate::GridCell, right: &crate::GridCell) -> bool {
    if !same_image(&left.cover, &right.cover) || !same_image(&left.cover_focus, &right.cover_focus)
    {
        return false;
    }
    // Image(None) is not equal even to its own clone, so derived cell
    // equality cannot describe content equality for placeholder tiles.
    left.label_key == right.label_key
        && left.check == right.check
        && left.heading == right.heading
        && left.name == right.name
        && left.glyph_key == right.glyph_key
        && left.stand_in == right.stand_in
        && left.has_cover == right.has_cover
        && left.has_cover_focus == right.has_cover_focus
        && left.cover_exact == right.cover_exact
        && left.hidden == right.hidden
        && left.disabled == right.disabled
        && left.favorite == right.favorite
        && left.badge == right.badge
        && left.tags == right.tags
        && left.top_label == right.top_label
        && left.wordmark == right.wordmark
        && left.is_empty == right.is_empty
        && left.has_placeholder == right.has_placeholder
        && left.placeholder == right.placeholder
        && left.fetched == right.fetched
        && left.opens == right.opens
        && left.now_playing == right.now_playing
}

fn publish_by<T: Clone + 'static>(
    current: &ModelRc<T>,
    rows: Vec<T>,
    same: impl Fn(&T, &T) -> bool,
    set: impl FnOnce(ModelRc<T>),
) {
    if current.row_count() == rows.len()
        && rows.iter().enumerate().all(|(i, row)| {
            current
                .row_data(i)
                .as_ref()
                .is_some_and(|old| same(old, row))
        })
    {
        // No new model means no delegate reset and no lost press state.
        return;
    }
    set(ModelRc::new(VecModel::from(rows)));
}

/// Republish `rows`, reusing the delegates where the list is still the
/// same list.
///
/// `same` asks whether a row's content is unchanged; `keyed` asks whether
/// two rows are the *same row*, which is a weaker question. When every
/// index still holds the same row, only the ones whose content moved are
/// written, in place, and Slint updates those delegates rather than
/// rebuilding the repeater.
///
/// That distinction is load-bearing. A replaced model resets every
/// delegate, and a freshly created element starts at its target value
/// with nothing to animate from, so a single changed row silently kills
/// every animation in the list: a toggle knob sliding, a tile's focus
/// zoom, a press cue mid-flight. Replacing is still right when the list
/// becomes a *different* list, because animating a knob between two
/// unrelated rows would be nonsense; that is what `keyed` protects.
pub fn publish_keyed<T: Clone + 'static>(
    current: &ModelRc<T>,
    rows: Vec<T>,
    same: impl Fn(&T, &T) -> bool,
    keyed: impl Fn(&T, &T) -> bool,
    set: impl FnOnce(ModelRc<T>),
) {
    publish_keyed_with(current, rows, same, keyed, set, |_, _, _| {});
}

/// `publish_keyed`, telling `written` about each row it writes in place
/// with the row it replaces.
fn publish_keyed_with<T: Clone + 'static>(
    current: &ModelRc<T>,
    rows: Vec<T>,
    same: impl Fn(&T, &T) -> bool,
    keyed: impl Fn(&T, &T) -> bool,
    set: impl FnOnce(ModelRc<T>),
    mut written: impl FnMut(usize, &T, &T),
) {
    if current.row_count() != rows.len() {
        set(ModelRc::new(VecModel::from(rows)));
        return;
    }
    let mut stale = Vec::new();
    for (i, row) in rows.iter().enumerate() {
        let Some(old) = current.row_data(i) else {
            set(ModelRc::new(VecModel::from(rows)));
            return;
        };
        if !keyed(&old, row) {
            set(ModelRc::new(VecModel::from(rows)));
            return;
        }
        if !same(&old, row) {
            stale.push((i, old));
        }
    }
    // No new model means no delegate reset and no lost press state.
    for (i, old) in stale {
        written(i, &old, &rows[i]);
        current.set_row_data(i, rows[i].clone());
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn empty_images_are_content_equal_but_focus_art_state_is_not() {
        let left = crate::GridCell::default();
        let mut right = crate::GridCell::default();
        assert!(same_cell(&left, &right));
        right.has_cover_focus = true;
        assert!(!same_cell(&left, &right));
    }

    #[test]
    fn identical_rows_skip_publication_but_changed_rows_publish() {
        let original = ModelRc::new(VecModel::from(vec![1, 2]));
        let mut published = false;
        publish(&original, vec![1, 2], |_| published = true);
        assert!(!published, "unchanged rows must not reset delegates");
        let mut changed = None;
        publish(&original, vec![1, 3], |rows| changed = Some(rows));
        assert_eq!(changed.and_then(|rows| rows.row_data(1)), Some(3));
        publish(&original, vec![], |rows| assert_eq!(rows.row_count(), 0));
    }

    #[test]
    fn a_changed_row_updates_in_place_instead_of_resetting_the_list() {
        // The delegate reset is what kills in-row animation, so a list
        // that is still the same list must never be replaced.
        let current = ModelRc::new(VecModel::from(vec![1, 2, 3]));
        let mut replaced = false;
        publish_keyed(
            &current,
            vec![1, 9, 3],
            PartialEq::eq,
            |_, _| true,
            |_| replaced = true,
        );
        assert!(!replaced, "same list must not reset delegates");
        assert_eq!(current.row_data(1), Some(9), "changed row written in place");
        assert_eq!(current.row_data(0), Some(1));
    }

    #[test]
    fn a_different_list_still_replaces_the_model() {
        let current = ModelRc::new(VecModel::from(vec![1, 2]));
        let mut replaced = None;
        publish_keyed(
            &current,
            vec![7, 8],
            PartialEq::eq,
            |_, _| false,
            |rows| replaced = Some(rows),
        );
        assert_eq!(
            replaced.and_then(|rows| rows.row_data(0)),
            Some(7),
            "a list of different rows resets, so nothing animates across them"
        );
        // A length change is always a different list.
        let mut resized = None;
        publish_keyed(
            &current,
            vec![1],
            PartialEq::eq,
            |_, _| true,
            |rows| {
                resized = Some(rows);
            },
        );
        assert_eq!(resized.map(|rows| rows.row_count()), Some(1));
    }

    #[test]
    fn only_art_arriving_in_its_own_slot_has_landed() {
        let placeholder = crate::GridCell {
            name: "Sonic".into(),
            fetched: true,
            ..Default::default()
        };
        let mut loaded = placeholder.clone();
        loaded.has_cover = true;
        let mut colored = placeholder.clone();
        colored.has_placeholder = true;
        let mut logo = loaded.clone();
        logo.fetched = false;
        let page = || ModelRc::new(VecModel::from(vec![placeholder.clone()]));
        assert_eq!(
            publish_cells(&page(), vec![colored], |_| {}),
            [0],
            "a cover's colour fades in too"
        );
        assert!(
            publish_cells(&page(), vec![logo], |_| {}).is_empty(),
            "a built-in logo cuts in"
        );
        let current = ModelRc::new(VecModel::from(vec![
            placeholder.clone(),
            placeholder.clone(),
        ]));
        let landed = publish_cells(&current, vec![placeholder.clone(), loaded.clone()], |_| {});
        assert_eq!(landed, [1]);
        assert!(
            publish_cells(&current, vec![placeholder.clone(), loaded.clone()], |_| {}).is_empty(),
            "art already showing does not land again"
        );
        let mut moved = loaded;
        moved.name = "Mario".into();
        let board = ModelRc::new(VecModel::from(vec![placeholder]));
        assert!(
            publish_hub_cells(&board, vec![moved], |_| {}).is_empty(),
            "a tile swapped into the slot brings its art with it"
        );
    }

    #[test]
    fn a_tile_repaints_when_its_icon_becomes_a_stand_in() {
        let icon = crate::GridCell {
            glyph_key: "icons/Script".into(),
            ..Default::default()
        };
        let mut stand_in = icon.clone();
        stand_in.stand_in = true;
        assert!(!same_cell(&icon, &stand_in));
    }

    #[test]
    fn a_cell_keeps_its_slot_while_its_art_loads() {
        let mut placeholder = crate::GridCell {
            name: "Sonic".into(),
            ..Default::default()
        };
        let mut loaded = placeholder.clone();
        loaded.has_cover = true;
        assert!(same_slot(&placeholder, &loaded), "same tile, new art");
        assert!(!same_cell(&placeholder, &loaded), "content did move");
        placeholder.name = "Mario".into();
        assert!(!same_slot(&placeholder, &loaded), "a different tile resets");
    }
}
