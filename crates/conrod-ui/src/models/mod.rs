//! The grid's data: the browser's rows, and the window of cells the sheet
//! instantiates of them.
//!
//! `rows` turns the review payload into one cheap view-model a frame (no
//! pictures), and `cells` is greycard's slot model: a fixed window of rows
//! around the ones on screen, a row always in the slot its number falls on
//! modulo the slots, so a scroll makes cells afresh only where rows left.

pub mod card_meta;
pub mod cells;
pub mod rows;

use slint::{Model, ModelRc, VecModel};

/// Write `rows` into a model in place: only what changed is drawn again, and
/// what is open, typed or pointed at in a row stays.
pub fn write_rows<T: Clone + PartialEq + 'static>(model: &VecModel<T>, rows: Vec<T>) {
    let len = rows.len();
    for (at, row) in rows.into_iter().enumerate() {
        match model.row_data(at) {
            Some(have) if have == row => {}
            Some(_) => model.set_row_data(at, row),
            None => model.push(row),
        }
    }
    while model.row_count() > len {
        model.remove(model.row_count() - 1);
    }
}

/// The list `shown` with `rows` written into it in place (see [`write_rows`]);
/// a new list while it is not one of ours yet.
pub fn kept<T: Clone + PartialEq + 'static>(shown: ModelRc<T>, rows: Vec<T>) -> ModelRc<T> {
    if let Some(list) = shown.as_any().downcast_ref::<VecModel<T>>() {
        write_rows(list, rows);
        return shown;
    }
    ModelRc::new(VecModel::from(rows))
}

/// Whether `rows` stand for the same things in the same order as the list does
/// now, by their `name`.
pub fn same_things<T, K: PartialEq>(
    shown: &impl Model<Data = T>,
    rows: &[T],
    name: impl Fn(&T) -> K,
) -> bool {
    shown.row_count() == rows.len()
        && rows.iter().enumerate().all(|(at, row)| {
            shown
                .row_data(at)
                .is_some_and(|old| name(&old) == name(row))
        })
}

/// [`kept`] for rows that each stand for one thing, by its `name`. While they are
/// the same things in the same order, each keeps its row; otherwise the list is a
/// new one, so nothing that is open or typed passes from one thing to another.
/// `lists` hands a row the lists its old self held.
pub fn kept_by<T, K>(
    shown: ModelRc<T>,
    mut rows: Vec<T>,
    name: impl Fn(&T) -> K,
    lists: impl Fn(T, &mut T),
) -> ModelRc<T>
where
    T: Clone + PartialEq + 'static,
    K: PartialEq,
{
    if !same_things(&shown, &rows, name) {
        return ModelRc::new(VecModel::from(rows));
    }
    for (old, new) in shown.iter().zip(&mut rows) {
        lists(old, new);
    }
    kept(shown, rows)
}

/// The list a row held, when the new one says the same; it is written in place.
pub fn kept_list<T: Clone + PartialEq + 'static>(
    shown: ModelRc<T>,
    new: &ModelRc<T>,
) -> ModelRc<T> {
    kept(shown, new.iter().collect())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[derive(Clone, PartialEq, Debug)]
    struct Row {
        id: i32,
        on: bool,
        words: ModelRc<i32>,
    }

    fn row(id: i32, on: bool) -> Row {
        Row {
            id,
            on,
            words: ModelRc::new(VecModel::from(vec![id])),
        }
    }

    fn written(shown: ModelRc<Row>, rows: Vec<Row>) -> ModelRc<Row> {
        kept_by(
            shown,
            rows,
            |row| row.id,
            |old, new| {
                new.words = kept_list(old.words, &new.words);
            },
        )
    }

    #[test]
    fn the_same_things_keep_their_list_and_others_get_a_new_one() {
        let first = written(ModelRc::default(), vec![row(1, false), row(2, false)]);
        let next = written(first.clone(), vec![row(1, true), row(2, false)]);
        assert_eq!(next, first, "written in place");
        assert!(next.row_data(0).unwrap().on);
        assert_eq!(next.row_data(1), first.row_data(1), "its own list too");
        let turned = written(next.clone(), vec![row(2, false), row(1, true)]);
        assert_ne!(turned, next);
        assert_eq!(turned.row_data(0).unwrap().id, 2);
    }
}
