use ratatui::prelude::*;
pub fn bar(width: usize, value: u64, total: u64, color: Color) -> Line<'static> {
    let cells = (value.min(total) as u128 * width as u128 / total as u128) as usize;
    let filled = cells.max(usize::from(value > 0 && width > 0));
    let mut active = "━".repeat(filled.saturating_sub(1));
    if filled > 0 {
        active.push('');
    }
    Line::from(vec![
        active.fg(color),
        "─".repeat(width - filled).dark_gray(),
    ])
}
