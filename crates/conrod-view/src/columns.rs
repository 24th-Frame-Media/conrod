//! Balanced columns for a page of cards: each card keeps its natural height,
//! and goes under the shortest column so far, so the columns end about level
//! and a card never moves above one that came before it in the same column.

/// For each card (by its estimated height), the column it goes in. Ties go
/// to the left. `columns` below 2 puts every card in column 0.
pub fn assign_columns(heights: &[f32], columns: usize) -> Vec<usize> {
    let columns = columns.max(1);
    let mut totals = vec![0.0f32; columns];
    heights
        .iter()
        .map(|height| {
            let mut best = 0;
            for (index, total) in totals.iter().enumerate() {
                if *total < totals[best] {
                    best = index;
                }
            }
            totals[best] += height.max(0.0);
            best
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn cards_fill_the_shortest_column() {
        // 300, 100, 100, 100, 100: the first stands alone on the left while
        // three short ones stack on the right; the columns then tie at 300
        // and the last card goes left.
        let at = assign_columns(&[300.0, 100.0, 100.0, 100.0, 100.0], 2);
        assert_eq!(at, vec![0, 1, 1, 1, 0]);
    }

    #[test]
    fn equal_cards_alternate_and_one_column_keeps_everything() {
        assert_eq!(assign_columns(&[1.0; 5], 3), vec![0, 1, 2, 0, 1]);
        assert_eq!(assign_columns(&[1.0; 3], 1), vec![0, 0, 0]);
        assert_eq!(assign_columns(&[1.0; 3], 0), vec![0, 0, 0]);
        assert!(assign_columns(&[], 2).is_empty());
    }
}
