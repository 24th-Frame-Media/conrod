//! Whether the review grid can take pointer or key input.
//!
//! Port of `frontend/src/lib/gridGuard.mjs`. A loading album has no
//! trustworthy frame list yet: cards under the overlay may be stale, and a key
//! aimed at a guessed frame must not decide anything. A grid with no visible
//! frame has nothing to act on either.

/// What the grid would act on: whether the album payload is still in flight,
/// and the frames left after the toolbar's filters.
#[derive(Debug, Clone, Copy)]
pub struct GridGuardInput<'a, T> {
    /// The album payload is still in flight (first load or a refresh).
    pub loading: bool,
    /// The frames the grid would act on, after the toolbar's filters.
    pub frames: Option<&'a [T]>,
}

impl<T> Default for GridGuardInput<'_, T> {
    fn default() -> Self {
        GridGuardInput {
            loading: false,
            frames: None,
        }
    }
}

/// False while loading or when no frame is visible; true when the grid can act.
pub fn can_use_grid<T>(input: Option<GridGuardInput<'_, T>>) -> bool {
    let Some(input) = input else {
        return false;
    };
    !input.loading && input.frames.is_some_and(|frames| !frames.is_empty())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_grid_is_usable_only_when_the_album_has_settled_and_a_frame_is_visible() {
        assert!(can_use_grid(Some(GridGuardInput {
            loading: false,
            frames: Some(&[1]),
        })));
        assert!(can_use_grid(Some(GridGuardInput {
            loading: false,
            frames: Some(&[1, 2]),
        })));
    }

    #[test]
    fn loading_blocks_every_click_and_key_even_when_stale_cards_are_still_mounted() {
        assert!(!can_use_grid(Some(GridGuardInput {
            loading: true,
            frames: Some(&[1]),
        })));
        assert!(!can_use_grid(Some(GridGuardInput {
            loading: true,
            frames: Some(&[] as &[i32]),
        })));
        assert!(!can_use_grid(Some(GridGuardInput {
            loading: true,
            frames: Some(&[1, 2]),
        })));
    }

    #[test]
    fn a_grid_with_no_visible_frame_has_nothing_to_act_on() {
        assert!(!can_use_grid(Some(GridGuardInput {
            loading: false,
            frames: Some(&[] as &[i32]),
        })));
        // `{frames: null}`, no argument and `null` are all `None` in Rust.
        assert!(!can_use_grid(Some(GridGuardInput::<i32> {
            loading: false,
            frames: None,
        })));
        assert!(!can_use_grid(None::<GridGuardInput<'_, i32>>));
    }

    #[test]
    fn only_an_explicit_loading_flag_blocks_a_missing_one_means_settled() {
        // A missing `loading` and an explicit `undefined` both mean settled.
        assert!(can_use_grid(Some(GridGuardInput {
            frames: Some(&[1]),
            ..GridGuardInput::default()
        })));
        assert!(can_use_grid(Some(GridGuardInput {
            loading: false,
            frames: Some(&[1]),
        })));
    }
}
