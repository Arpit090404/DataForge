pub(super) fn bounded_rows(count: usize, max: usize) -> bool {
    (1..=max).contains(&count)
}

pub(super) fn finite_number(cell: Option<&str>) -> Option<f64> {
    cell.and_then(|text| text.parse::<f64>().ok()).filter(|number| number.is_finite())
}
