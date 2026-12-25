//! `GridTemplateAreasValueTest` — `grid-template-areas`: a picture of a grid in words.
//!
//! Not repeated: that rows of different lengths are malformed, and that nothing in quotes is nothing at all.
//! `style::values` has the first in `malformed_values_are_none` and the second in
//! `grid_areas_are_bounded_by_lines_counted_from_one`.

use ldlib2::gui::ui::style::values::{StyleValue, ValueKind};
use taffy::GridTemplateArea;

use crate::{read, reads_back};

#[track_caller]
fn areas(text: &str) -> Vec<GridTemplateArea<String>> {
    match read(ValueKind::GridAreas, text) {
        Some(StyleValue::GridAreas(areas)) => areas,
        other => panic!("{text} is {other:?}"),
    }
}

/// The lines of an area: the rows it is between, and the columns.
#[track_caller]
fn lines(areas: &[GridTemplateArea<String>], name: &str) -> ([u16; 2], [u16; 2]) {
    let area = areas.iter().find(|area| area.name == name).unwrap();
    (
        [area.row_start, area.row_end],
        [area.column_start, area.column_end],
    )
}

/// `testParseSingleRow`, `testParseMultipleRows`, `testParseSingleCellPerRow`.
#[test]
fn an_area_is_between_the_lines_around_its_cells() {
    let text = r#""header header header""#;
    let one = areas(text);
    assert_eq!(one.len(), 1);
    assert_eq!(lines(&one, "header"), ([1, 2], [1, 4]));
    reads_back(ValueKind::GridAreas, text, text);

    let text = r#""header header header" "nav main aside" "footer footer footer""#;
    let page = areas(text);
    assert_eq!(page.len(), 5);
    assert_eq!(lines(&page, "header"), ([1, 2], [1, 4]));
    assert_eq!(lines(&page, "nav"), ([2, 3], [1, 2]));
    assert_eq!(lines(&page, "main"), ([2, 3], [2, 3]));
    assert_eq!(lines(&page, "footer"), ([3, 4], [1, 4]));
    reads_back(ValueKind::GridAreas, text, text);

    let text = r#""header" "main" "footer""#;
    let column = areas(text);
    assert_eq!(column.len(), 3);
    assert_eq!(lines(&column, "header"), ([1, 2], [1, 2]));
    assert_eq!(lines(&column, "main"), ([2, 3], [1, 2]));
    assert_eq!(lines(&column, "footer"), ([3, 4], [1, 2]));
    reads_back(ValueKind::GridAreas, text, text);
}

/// `testParseEmptyCells`.
#[test]
fn a_dot_is_a_cell_without_an_area() {
    let text = r#""header header ." "nav main aside""#;
    let page = areas(text);
    assert_eq!(page.len(), 4);
    assert_eq!(lines(&page, "header"), ([1, 2], [1, 3]));
    reads_back(ValueKind::GridAreas, text, text);
}

/// `testParseMultilineFormat`.
#[test]
fn rows_may_be_on_lines_of_their_own() {
    let text = r#"
        "header header header"
        "nav main aside"
        "footer footer footer"
    "#;
    let in_one = r#""header header header" "nav main aside" "footer footer footer""#;
    assert_eq!(areas(text), areas(in_one));
}

/// `testParseComplexLayout`.
#[test]
fn an_area_may_go_over_several_rows() {
    let text = r#""header header header header" "sidebar content content aside" "sidebar footer footer footer""#;
    let page = areas(text);
    assert_eq!(page.len(), 5);
    assert_eq!(lines(&page, "sidebar"), ([2, 4], [1, 2]));
    assert_eq!(lines(&page, "content"), ([2, 3], [2, 4]));
    reads_back(ValueKind::GridAreas, text, text);
}
