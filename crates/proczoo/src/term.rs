//! Terminal colour detection.

use proczoo_render::halfblock::ColorMode;

use crate::ColorChoice;

/// Picks the colour mode. macOS Terminal.app cannot show 24-bit colour, so it
/// gets the palette-aware 256-colour mapping unless it says otherwise.
pub fn detect_color(choice: ColorChoice) -> ColorMode {
    match choice {
        ColorChoice::Truecolor => ColorMode::TrueColor,
        ColorChoice::Ansi256 => ColorMode::Ansi256,
        ColorChoice::Auto => {
            let colorterm = std::env::var("COLORTERM").unwrap_or_default();
            let program = std::env::var("TERM_PROGRAM").unwrap_or_default();
            let says_truecolor = matches!(colorterm.as_str(), "truecolor" | "24bit");
            let windows_terminal = std::env::var_os("WT_SESSION").is_some();
            let known_truecolor = matches!(
                program.as_str(),
                "iTerm.app" | "WezTerm" | "ghostty" | "vscode" | "Hyper" | "Tabby"
            );
            if says_truecolor || windows_terminal || known_truecolor {
                ColorMode::TrueColor
            } else {
                ColorMode::Ansi256
            }
        }
    }
}
