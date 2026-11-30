//! Kitty graphics protocol encoder (Kitty, Ghostty, WezTerm, Konsole …).
//!
//! The image is always sent pre-scaled by an integer factor and **without**
//! a cell size (`c`/`r`), so the terminal shows it pixel for pixel and never
//! resamples it.

use base64::Engine as _;
use base64::engine::general_purpose::STANDARD;

use crate::{Framebuffer, Palette};

/// Maximum payload per escape sequence chunk, as required by the protocol.
const CHUNK: usize = 4096;

/// Encodes the framebuffer (scaled by `scale`) as a transmit-and-display
/// command. Transparent pixels stay transparent (alpha 0).
pub fn encode(fb: &Framebuffer, palette: &Palette, scale: usize) -> String {
    let scaled = fb.scaled(scale.max(1));
    let rgba = scaled.to_rgba(palette, None);
    let payload = STANDARD.encode(rgba);
    let mut out = String::with_capacity(payload.len() + 64);
    let bytes = payload.as_bytes();
    let chunks: Vec<&[u8]> = bytes.chunks(CHUNK).collect();
    for (i, chunk) in chunks.iter().enumerate() {
        let more = u8::from(i + 1 < chunks.len());
        // base64 output is ASCII, so this is valid UTF-8.
        let data = std::str::from_utf8(chunk).unwrap_or_default();
        if i == 0 {
            out.push_str(&format!(
                "\x1b_Ga=T,f=32,q=2,s={},v={},m={more};{data}\x1b\\",
                scaled.width(),
                scaled.height()
            ));
        } else {
            out.push_str(&format!("\x1b_Gm={more};{data}\x1b\\"));
        }
    }
    out
}

/// Query that asks the terminal whether it understands the protocol,
/// followed by a primary device attributes request (`ESC [ c`). Every
/// terminal answers DA1; only Kitty-capable ones answer the graphics query
/// first. So: if the DA1 reply arrives without a `_G…OK` before it, the
/// protocol is unsupported, and nobody has to wait for a timeout.
pub const SUPPORT_QUERY: &str = "\x1b_Gi=31,s=1,v=1,a=q,t=d,f=24;AAAA\x1b\\\x1b[c";

/// Result of scanning terminal replies to [`SUPPORT_QUERY`].
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum QueryReply {
    /// The graphics OK and the DA1 reply both arrived.
    Supported,
    /// DA1 arrived without a graphics OK.
    Unsupported,
    /// DA1 has not arrived yet. Keep reading until it does (or a timeout),
    /// even if the OK was already seen; otherwise the DA1 bytes arrive after
    /// raw mode is off and get echoed into the user's prompt.
    Incomplete {
        /// Whether the graphics OK was already seen.
        ok_seen: bool,
    },
}

/// Interprets the bytes read from the terminal so far.
pub fn parse_reply(bytes: &[u8]) -> QueryReply {
    let text = String::from_utf8_lossy(bytes);
    let ok_seen = text.contains("_Gi=31;OK");
    // DA1 reply: ESC [ ? <params> c
    let da1_seen = text
        .find("\x1b[?")
        .is_some_and(|start| text[start..].contains('c'));
    match (ok_seen, da1_seen) {
        (true, true) => QueryReply::Supported,
        (false, true) => QueryReply::Unsupported,
        (ok_seen, false) => QueryReply::Incomplete { ok_seen },
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::Rgb;

    #[test]
    fn chunks_and_header() {
        let palette = Palette::new(vec![Rgb(1, 2, 3)]);
        let mut fb = Framebuffer::new(40, 40);
        fb.clear(1);
        let s = encode(&fb, &palette, 2);
        assert!(s.starts_with("\x1b_Ga=T,f=32,q=2,s=80,v=80,m=1;"));
        assert!(s.ends_with("\x1b\\"));
        // 80*80*4 bytes → 34134 base64 chars → 9 chunks, last has m=0.
        assert_eq!(s.matches("\x1b_G").count(), 9);
        assert_eq!(s.matches("m=0;").count(), 1);
        assert!(
            !s.contains(",c=") && !s.contains(",r="),
            "never let the terminal rescale"
        );
    }

    #[test]
    fn reply_parsing() {
        let incomplete = |ok_seen| QueryReply::Incomplete { ok_seen };
        assert_eq!(parse_reply(b""), incomplete(false));
        assert_eq!(
            parse_reply(b"\x1b_Gi=31;OK\x1b\\"),
            incomplete(true),
            "keep reading until DA1"
        );
        assert_eq!(
            parse_reply(b"\x1b_Gi=31;OK\x1b\\\x1b[?62;22c"),
            QueryReply::Supported
        );
        assert_eq!(parse_reply(b"\x1b[?62;22c"), QueryReply::Unsupported);
        assert_eq!(parse_reply(b"\x1b[?62;2"), incomplete(false));
    }
}
