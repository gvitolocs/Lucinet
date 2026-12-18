/* This Source Code Form is subject to the terms of the Mozilla Public
 * License, v. 2.0. If a copy of the MPL was not distributed with this
 * file, You can obtain one at https://mozilla.org/MPL/2.0/. */

//! The stand-in responses a `$redirect` filter can point a request at.
//!
//! These are the safe noop resources of the adblockers' redirect engines, written from scratch: what each one has to be is
//! a fact about the web, not a line of anyone's code — a script that evaluates to nothing, a stylesheet with no rules, a
//! document with no body, a JSON document that parses, an image that is one transparent pixel and small enough that the
//! decoder never notices it. Nothing here runs, decodes or links to anything, and the bodies are `&'static [u8]`: a payload
//! is a constant, so answering a redirect allocates nothing and reads no file and no socket.
//!
//! A payload is deliberately *empty* rather than *plausible*. `noopjs` is the smallest script a `<script>` tag can load
//! without an error, so a page whose ad loader was stubbed carries on asking its own code for an ad slot and getting none
//! instead of dying on a cancelled request.

use crate::ResourceType;

/// What to answer a redirected request with: the `Content-Type` to report and the bytes to hand over.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct RedirectPayload {
    /// The MIME type to serve the body under.
    pub mime: &'static str,
    /// The body, exactly as it is served.
    pub body: &'static [u8],
}

/// An empty module body: `(() => {})()` parses under both the classic and the `type="module"` script forms, declares
/// nothing and returns nothing, so a page that called into the stubbed script is left with its own state untouched.
pub const NOOPJS: RedirectPayload = RedirectPayload { mime: "application/javascript; charset=utf-8", body: b"(() => {})();" };

/// A stylesheet with no rules in it. The comment is there so the served text is not empty: some pages read
/// `sheet.cssRules.length` and an empty file makes a parser report a load error where a rule-less file does not.
pub const NOOPCSS: RedirectPayload = RedirectPayload { mime: "text/css; charset=utf-8", body: b"/* lucinet noop */\n" };

/// No body at all, offered as `text/plain`. The answer for a beacon, an XHR or anything else whose type we cannot name.
pub const EMPTY: RedirectPayload = RedirectPayload { mime: "text/plain; charset=utf-8", body: b"" };

/// The shortest document that is a document: a doctype, an empty title, no body to lay out.
pub const NOOPHTML: RedirectPayload = RedirectPayload { mime: "text/html; charset=utf-8", body: b"<!doctype html><title></title>" };

/// An empty JSON object, which parses everywhere `{}` is a valid value.
pub const NOOPJSON: RedirectPayload = RedirectPayload { mime: "application/json", body: b"{}" };

/// One transparent pixel, GIF89a: 43 bytes, a two-entry global colour table whose first entry the graphics-control
/// extension marks transparent, and one LZW-coded index-0 pixel followed by end-of-information.
pub const GIF_1X1: RedirectPayload =
    RedirectPayload { mime: "image/gif", body: b"GIF89a\x01\0\x01\0\x80\0\0\0\0\0\xff\xff\xff!\xf9\x04\x01\0\0\0\0,\0\0\0\0\x01\0\x01\0\0\x02\x02D\x01\0;" };

/// Two transparent pixels on a side, as an 8-bit RGBA PNG: `file(1)` reads it as `2 x 2, 8-bit/color RGBA, non-interlaced`.
/// It is a pair rather than one pixel because some ad markup sets a background image and reads its natural size, and a
/// 2x2 source keeps that code on the path it takes for a real sprite.
pub const PNG_2X2: RedirectPayload = RedirectPayload {
    mime: "image/png",
    body: b"\x89PNG\r\n\x1a\n\0\0\0\rIHDR\0\0\0\x02\0\0\0\x02\x08\x06\0\0\0r\xb6\r$\0\0\0\x0bIDATx\xdac\x60@\x07\0\0\x12\0\x01\xe4U\x8d\xe7\0\0\0\0IEND\xaeB`\x82",
};

/// Every resource this module can serve, under the name a filter writes. [`lookup`] answers from the alias table beside
/// it; this is the same set for a caller that lists what is available.
pub const ALL: &[(&str, RedirectPayload)] = &[
    ("noopjs", NOOPJS),
    ("noopcss", NOOPCSS),
    ("empty", EMPTY),
    ("noop.html", NOOPHTML),
    ("noop.json", NOOPJSON),
    ("1x1.gif", GIF_1X1),
    ("2x2-transparent.png", PNG_2X2),
];

/// The names the adblockers' redirect engines accept for the same resource, lower-cased, after any `dir/dir/file.txt`
/// path prefix has been cut off. A list writes the short name; the long ones are what an older list or another engine's
/// port of the same resource says, and accepting them costs a table.
const ALIASES: &[(&str, RedirectPayload)] = &[
    ("noopjs", NOOPJS),
    ("noop.js", NOOPJS),
    ("no-op.js", NOOPJS),
    ("noopjavascript", NOOPJS),
    ("no-op-javascript", NOOPJS),
    ("noopcss", NOOPCSS),
    ("noop.css", NOOPCSS),
    ("no-op.css", NOOPCSS),
    ("noopstyles", NOOPCSS),
    ("empty", EMPTY),
    ("noop", EMPTY),
    ("no-op", EMPTY),
    ("no-op.txt", EMPTY),
    ("nooptext", EMPTY),
    ("noop.html", NOOPHTML),
    ("no-op.html", NOOPHTML),
    ("noophtml", NOOPHTML),
    ("noop.json", NOOPJSON),
    ("no-op.json", NOOPJSON),
    ("noopjson", NOOPJSON),
    ("1x1.gif", GIF_1X1),
    ("noop-1x1.gif", GIF_1X1),
    ("no-op.gif", GIF_1X1),
    ("noopgif", GIF_1X1),
    ("2x2-transparent.png", PNG_2X2),
    ("noop-2x2.png", PNG_2X2),
    ("no-op.png", PNG_2X2),
    ("nooppng", PNG_2X2),
];

/// The resource a `$redirect` filter asks for by name.
///
/// `*` and an empty name mean "whatever fits this request", and `fallback_kind` is what the request was, so the answer is
/// the stub of that type: a script gets the empty script, an image the transparent pixel, a subframe the empty document.
/// Any other unknown name gives `None` — a filter that asks for a resource this browser does not have is not answered with
/// a guess, because a guess served under the wrong MIME type is how a stub becomes a broken page.
pub fn lookup(name: &str, fallback_kind: ResourceType) -> Option<RedirectPayload> {
    let name = normalise(name);
    if name.is_empty() || name == "*" {
        return Some(match fallback_kind {
            ResourceType::Script => NOOPJS,
            ResourceType::Stylesheet => NOOPCSS,
            ResourceType::Image => GIF_1X1,
            ResourceType::Document | ResourceType::Subdocument | ResourceType::Popup => NOOPHTML,
            _ => EMPTY,
        });
    }
    ALIASES.iter().find(|(alias, _)| *alias == name).map(|(_, payload)| *payload)
}

/// Lower-case, trimmed, and cut to the last path segment: lists occasionally name a resource by its file path inside the
/// extension (`.../js/1x1.gif`), and the file name is the resource.
fn normalise(name: &str) -> String {
    let name = name.trim();
    let tail = match name.rfind('/') {
        Some(i) => &name[i + 1..],
        None => name,
    };
    let tail = match tail.find('?') {
        Some(i) => &tail[..i],
        None => tail,
    };
    tail.trim().to_ascii_lowercase()
}

#[cfg(test)]
mod tests {
    use super::*;
    use ResourceType as T;

    /// Every name a filter can write — the short one, the aliases an older list or another engine's port says, any
    /// `dir/dir/file.txt` path prefix around it, in any case — reaches the same payload. An unknown name is not answered
    /// with a guess, and `*` or an empty name follows the type of the request that was redirected.
    #[test]
    fn every_name_a_filter_can_write_reaches_a_resource() {
        for (name, expected) in ALL {
            assert_eq!(lookup(name, T::Other), Some(*expected), "{name}");
            assert_eq!(lookup(&name.to_uppercase(), T::Other), Some(*expected), "{name} upper-cased");
            assert_eq!(lookup(&format!("chrome-extension://abc/js/{name}"), T::Other), Some(*expected), "{name} as a path");
        }
        assert_eq!(lookup("no-op.js", T::Other), Some(NOOPJS));
        assert_eq!(lookup("noopjavascript", T::Other), Some(NOOPJS));
        assert_eq!(lookup("no-op.txt", T::Other), Some(EMPTY));
        assert_eq!(lookup("noop-2x2.png", T::Other), Some(PNG_2X2));
        assert_eq!(lookup("  NoOp.CSS  ", T::Other), Some(NOOPCSS));

        assert_eq!(lookup("no-such-resource", T::Script), None);
        assert_eq!(lookup("adsbygoogle.js", T::Script), None);
        assert_eq!(lookup("//", T::Other), Some(EMPTY)); // nothing left after the last slash is the empty name

        assert_eq!(lookup("*", T::Script), Some(NOOPJS));
        assert_eq!(lookup("", T::Script), Some(NOOPJS));
        assert_eq!(lookup("*", T::Stylesheet), Some(NOOPCSS));
        assert_eq!(lookup("*", T::Image), Some(GIF_1X1));
        assert_eq!(lookup("*", T::Subdocument), Some(NOOPHTML));
        assert_eq!(lookup("*", T::XmlHttpRequest), Some(EMPTY));
        assert_eq!(lookup("*", T::Font), Some(EMPTY));
    }

    /// Each body is what its MIME type says it is: a script that is one empty expression statement, a comment so a
    /// stylesheet is not empty, nothing at all, a document with no body, an empty JSON object, and a MIME type for every
    /// resource.
    #[test]
    fn each_body_is_what_its_mime_type_says_it_is() {
        assert_eq!(NOOPJS.body, b"(() => {})();");
        assert_eq!(NOOPJS.body.iter().filter(|&&b| b == b'(').count(), 3);
        assert_eq!(NOOPJS.body.iter().filter(|&&b| b == b')').count(), 3);
        assert_eq!(NOOPJS.mime, "application/javascript; charset=utf-8");

        assert_eq!(EMPTY.body, b"");
        assert_eq!(NOOPJSON.body, b"{}");
        assert_eq!(NOOPHTML.body, b"<!doctype html><title></title>");
        assert!(NOOPCSS.body.starts_with(b"/*") && NOOPCSS.body.ends_with(b"*/\n"));
        for (_, payload) in ALL {
            assert!(!payload.mime.is_empty());
        }
    }

    /// 43 bytes, the GIF89a header, and the trailer: the shape `file(1)` reads as a one-by-one image.
    #[test]
    fn one_by_one_gif_is_whole() {
        assert_eq!(GIF_1X1.body.len(), 43);
        assert_eq!(&GIF_1X1.body[..6], b"GIF89a");
        assert_eq!(*GIF_1X1.body.last().unwrap(), b';');
        // Logical screen descriptor: 1x1, global colour table present and two entries deep.
        assert_eq!(&GIF_1X1.body[6..13], &[1, 0, 1, 0, 0x80, 0, 0]);
        // Graphics control extension, 4 bytes, transparent flag set, transparent index 0.
        assert_eq!(&GIF_1X1.body[19..27], &[0x21, 0xf9, 0x04, 0x01, 0, 0, 0x00, 0x00]);
        assert_eq!(decode_gif_index(&GIF_1X1.body[37..42]), Some(vec![0]));
    }

    /// The two-bit LZW stream of the GIF above, decoded here so the payload is checked rather than trusted: clear, the
    /// index-0 pixel, end-of-information.
    fn decode_gif_index(data: &[u8]) -> Option<Vec<u8>> {
        let min = u32::from(*data.first()?);
        let mut blocks = Vec::new();
        let mut i = 1;
        while i < data.len() {
            let n = data[i] as usize;
            i += 1;
            if n == 0 {
                break;
            }
            blocks.extend_from_slice(data.get(i..i + n)?);
            i += n;
        }
        let clear = 1u32 << min;
        let eoi = clear + 1;
        let mut dict: Vec<Vec<u8>> = (0..clear).map(|c| vec![c as u8]).chain([vec![], vec![]]).collect();
        let mut size = min + 1;
        let mut next = eoi + 1;
        let mut prev: Option<Vec<u8>> = None;
        let mut out: Vec<u8> = Vec::new();
        let mut acc: u32 = 0;
        let mut bits = 0u32;
        for byte in blocks {
            acc |= u32::from(byte) << bits;
            bits += 8;
            while bits >= size {
                let code = acc & ((1 << size) - 1);
                acc >>= size;
                bits -= size;
                if code == clear {
                    size = min + 1;
                    next = eoi + 1;
                    prev = None;
                    continue;
                }
                if code == eoi {
                    return Some(out);
                }
                let known = dict.get(code as usize).filter(|e| !e.is_empty()).map(|e| (e.clone(), e[0]));
                let entry = match known {
                    Some((e, first)) => {
                        if let Some(p) = &prev {
                            let mut grown = p.clone();
                            grown.push(first);
                            dict.push(grown);
                        }
                        e
                    }
                    _ => {
                        let p = prev.as_ref()?;
                        let mut grown = p.clone();
                        grown.push(p[0]);
                        dict.push(grown.clone());
                        grown
                    }
                };
                out.extend_from_slice(&entry);
                prev = Some(entry);
                next += 1;
                if next >= (1 << size) && size < 12 {
                    size += 1;
                }
            }
        }
        Some(out)
    }

    /// The PNG's chunk framing: three chunks, the declared lengths right and every CRC matching the bytes it covers.
    #[test]
    fn two_by_two_png_chunks_add_up() {
        let b = PNG_2X2.body;
        assert_eq!(&b[..8], &[0x89, b'P', b'N', b'G', b'\r', b'\n', 0x1a, b'\n']);
        let mut i = 8;
        let mut seen: Vec<&str> = Vec::new();
        while i < b.len() {
            let len = u32::from_be_bytes([b[i], b[i + 1], b[i + 2], b[i + 3]]) as usize;
            let tag = std::str::from_utf8(&b[i + 4..i + 8]).unwrap();
            let crc = u32::from_be_bytes([b[i + 8 + len], b[i + 9 + len], b[i + 10 + len], b[i + 11 + len]]);
            assert_eq!(crc, crc32(&b[i + 4..i + 8 + len]), "{tag} CRC");
            seen.push(tag);
            i += 12 + len;
        }
        assert_eq!(i, b.len(), "the chunks fill the body exactly");
        assert_eq!(seen, ["IHDR", "IDAT", "IEND"]);
        // IHDR: 2x2, 8-bit depth, colour type 6 (RGBA), no interlace.
        assert_eq!(&b[16..25], &[0, 0, 0, 2, 0, 0, 0, 2, 8]);
        assert_eq!(b[25], 6);
        assert_eq!(b[28], 0);
    }

    fn crc32(bytes: &[u8]) -> u32 {
        let mut crc = !0u32;
        for &byte in bytes {
            crc ^= u32::from(byte);
            for _ in 0..8 {
                let mask = (crc & 1).wrapping_neg();
                crc = (crc >> 1) ^ (0xedb8_8320 & mask);
            }
        }
        !crc
    }
}
