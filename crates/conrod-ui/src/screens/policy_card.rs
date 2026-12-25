//! What a shoot type looks for and reads, as the switches of the box under it
//! (`panel/review-sheets/policy-card.slint`): the Import sheet and the Shoot
//! settings sheet draw the same one.

use std::cell::RefCell;
use std::collections::BTreeSet;

use slint::{ModelRc, SharedString, VecModel};

use conrod_view::i18n::t;
use conrod_view::import_sheet::spoken_list;
use conrod_view::preset_policy::{needs_label, Row, Summary};

use crate::{PolicyGroupView, PolicyRowView};

thread_local! {
    /// The headings whose unusable rows are unfolded, by title.
    static FOLDS: RefCell<BTreeSet<String>> = const { RefCell::new(BTreeSet::new()) };
}

/// Open or close a heading's fold.
pub fn fold(title: &str) {
    FOLDS.with(|folds| {
        let mut folds = folds.borrow_mut();
        if !folds.remove(title) {
            folds.insert(title.to_string());
        }
    });
}

fn model<T: Clone + 'static>(items: Vec<T>) -> ModelRc<T> {
    ModelRc::new(VecModel::from(items))
}

/// One row, with the reason it waits or the album's own tag.
fn row_view(summary: &Summary, row: &Row) -> PolicyRowView {
    let note = if row.blocked {
        t(&needs_label(summary, row), None, None)
    } else {
        String::new()
    };
    let tag = match (row.overridden && !row.blocked, row.default) {
        (false, _) => String::new(),
        (true, true) => t("off for this album", None, None),
        (true, false) => t("on for this album", None, None),
    };
    PolicyRowView {
        key: row.key.clone().into(),
        label: t(&row.label, None, None).into(),
        ticked: row.on,
        blocked: row.blocked,
        note: note.into(),
        tag: tag.into(),
    }
}

/// Rows dealt into two columns line by line, so a pair shares a line.
fn columns(rows: Vec<PolicyRowView>) -> (ModelRc<PolicyRowView>, ModelRc<PolicyRowView>) {
    let mut left = Vec::new();
    let mut right = Vec::new();
    for (at, row) in rows.into_iter().enumerate() {
        if at % 2 == 0 {
            left.push(row);
        } else {
            right.push(row);
        }
    }
    (model(left), model(right))
}

/// One heading: the rows a click can use, and the others behind a fold.
fn group(summary: &Summary, title: &str, rows: &[Row]) -> PolicyGroupView {
    let title = t(title, None, None);
    let (blocked, usable): (Vec<&Row>, Vec<&Row>) = rows.iter().partition(|row| row.blocked);
    let views = |rows: Vec<&Row>| rows.into_iter().map(|row| row_view(summary, row)).collect();
    let more = if blocked.is_empty() {
        String::new()
    } else {
        t(
            "More ({count})",
            Some(&[("count", blocked.len().to_string())]),
            None,
        )
    };
    let (left, right) = columns(views(usable));
    PolicyGroupView {
        open: FOLDS.with(|folds| folds.borrow().contains(&title)),
        title: title.into(),
        left,
        right,
        blocked: model(views(blocked)),
        more: more.into(),
        moments: SharedString::default(),
    }
}

/// The box's headings: what the shoot looks for, what it reads, and its
/// moments. The two moment switches are never folded: both are the
/// photographer's, with a note when ranking waits for spotting.
pub fn groups(summary: &Summary) -> Vec<PolicyGroupView> {
    let mut groups = vec![
        group(summary, "Look for", &summary.detects),
        group(summary, "Read", &summary.reads),
    ];
    let moments = &summary.moments;
    if !moments.vocabulary.is_empty() {
        let (left, right) = columns(vec![
            row_view(summary, &moments.detect),
            row_view(summary, &moments.rank),
        ]);
        let words: Vec<&str> = moments
            .vocabulary
            .iter()
            .map(|moment| moment.label.as_str())
            .collect();
        groups.push(PolicyGroupView {
            title: t("Moments", None, None).into(),
            left,
            right,
            blocked: model(Vec::new()),
            more: SharedString::default(),
            open: false,
            moments: spoken_list(&words).into(),
        });
    }
    groups
}
