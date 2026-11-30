//! Text sprites: one character per pixel, mapped to palette indices through a
//! legend. The `.pxl` files with frames and metadata build on this.

use crate::Framebuffer;

/// Parses a character matrix into a framebuffer.
///
/// `.` is always transparent. Every other character must appear in `legend`.
/// Blank lines at the start and end are ignored; all rows must have equal width.
pub fn parse_matrix(text: &str, legend: &[(char, u8)]) -> Result<Framebuffer, String> {
    let rows: Vec<&str> = text
        .lines()
        .map(str::trim_end)
        .skip_while(|l| l.is_empty())
        .collect();
    let rows: Vec<&str> = {
        let mut r = rows;
        while r.last().is_some_and(|l| l.is_empty()) {
            r.pop();
        }
        r
    };
    let height = rows.len();
    let width = rows.first().map_or(0, |r| r.chars().count());
    let mut fb = Framebuffer::new(width, height);
    for (y, row) in rows.iter().enumerate() {
        if row.chars().count() != width {
            return Err(format!(
                "row {y} has {} pixels, expected {width}",
                row.chars().count()
            ));
        }
        for (x, ch) in row.chars().enumerate() {
            if ch == '.' {
                continue;
            }
            let index = legend
                .iter()
                .find(|(c, _)| *c == ch)
                .map(|(_, i)| *i)
                .ok_or_else(|| format!("unknown colour '{ch}' at ({x}, {y})"))?;
            fb.set(x, y, index);
        }
    }
    Ok(fb)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_and_validates() {
        let fb = parse_matrix("\n.A\nB.\n", &[('A', 1), ('B', 2)]).unwrap();
        assert_eq!((fb.width(), fb.height()), (2, 2));
        assert_eq!(fb.pixels(), &[0, 1, 2, 0]);
        assert!(parse_matrix("AB\nA", &[('A', 1), ('B', 2)]).is_err());
        assert!(parse_matrix("Z", &[('A', 1)]).is_err());
    }
}
