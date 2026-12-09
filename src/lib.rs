// SPDX-License-Identifier: GPL-3.0-or-later
//! colcrt — filter nroff output for CRT previewing.
//!
//! Faithful port of util-linux `colcrt(1)`: maintains a 132-column line
//! buffer plus an underline row. `_` becomes a space in the text row and
//! a `-` dash in the underline row printed on the following line;
//! `ESC 8`/`ESC 7` rub out characters; lines longer than 132 columns
//! are truncated and the remainder of the input line discarded.

#![forbid(unsafe_code)]
#![warn(missing_docs)]

use unicode_width::UnicodeWidthChar;

const OUTPUT_COLS: usize = 132;

/// Decode input bytes to wide chars. In UTF-8 mode an invalid sequence
/// truncates the stream (as `getwc` hitting `WEOF` would); in single-byte
/// mode each byte maps to its value and bytes >= 0x80 end the stream.
fn decode(data: &[u8], utf8: bool) -> Vec<u32> {
    if !utf8 {
        return data
            .iter()
            .take_while(|&&b| b < 0x80)
            .map(|&b| b as u32)
            .collect();
    }
    let mut out = Vec::with_capacity(data.len());
    let mut i = 0;
    while i < data.len() {
        let b = data[i];
        if b < 0x80 {
            out.push(b as u32);
            i += 1;
            continue;
        }
        let (len, mut cp) = if b >= 0xf0 {
            (4usize, (b & 0x07) as u32)
        } else if b >= 0xe0 {
            (3, (b & 0x0f) as u32)
        } else if b >= 0xc0 {
            (2, (b & 0x1f) as u32)
        } else {
            break;
        };
        if i + len > data.len() {
            break;
        }
        let mut ok = true;
        for k in 1..len {
            let cb = data[i + k];
            if cb & 0xc0 != 0x80 {
                ok = false;
                break;
            }
            cp = (cp << 6) | (cb & 0x3f) as u32;
        }
        if !ok || cp > 0x10ffff || (0xd800..0xe000).contains(&cp) {
            break;
        }
        out.push(cp);
        i += len;
    }
    out
}

/// `iswprint`/`iswspace` for the active locale.
struct Col {
    utf8: bool,
}

impl Col {
    fn is_wprint(&self, c: u32) -> bool {
        if !self.utf8 {
            return (0x20..0x7f).contains(&c);
        }
        let Some(ch) = char::from_u32(c) else {
            return false;
        };
        !ch.is_control() && UnicodeWidthChar::width(ch).is_some()
    }

    fn is_wspace(&self, c: u32) -> bool {
        if !self.utf8 {
            return c == b' ' as u32 || (0x09..=0x0d).contains(&c);
        }
        char::from_u32(c)
            .map(|ch| ch.is_whitespace())
            .unwrap_or(false)
    }
}

/// Emit `c` like `putwc`/`fputws`: UTF-8 in UTF-8 locales, raw byte in
/// single-byte locales (decoder guarantees c < 0x80 there).
fn put_char(out: &mut Vec<u8>, c: u32, utf8: bool) {
    if utf8 {
        if let Some(ch) = char::from_u32(c) {
            let mut buf = [0u8; 4];
            out.extend_from_slice(ch.encode_utf8(&mut buf).as_bytes());
        }
    } else if c <= 0xff {
        out.push(c as u8);
    }
}

/// Filter state mirroring `struct colcrt_control` plus the I/O position.
pub struct ColCrt {
    line: [u32; OUTPUT_COLS + 1],
    line_under: [u32; OUTPUT_COLS + 1],
    print_nl: bool,
    need_line_under: bool,
    no_underlining: bool,
    half_lines: bool,
    utf8: bool,
    /// Whether the current input supports ftell/fseek. On pipes the C
    /// code's skip loop fails and processing stops at the first >132-col
    /// line; regular files skip to the next newline instead.
    seekable: bool,
}

impl ColCrt {
    /// Create a filter; `no_underlining` is `-`/`--no-underlining`,
    /// `half_lines` is `-2`/`--half-lines`.
    pub fn new(no_underlining: bool, half_lines: bool, utf8: bool) -> Self {
        Self {
            line: [0; OUTPUT_COLS + 1],
            line_under: [b' ' as u32; OUTPUT_COLS + 1],
            print_nl: false,
            need_line_under: false,
            no_underlining,
            half_lines,
            utf8,
            seekable: true,
        }
    }

    /// Set whether inputs are seekable (regular files) or not (pipes).
    pub fn set_seekable(&mut self, seekable: bool) {
        self.seekable = seekable;
    }

    /// Process one input file (`wmemset` of the two rows, flags persist
    /// across files exactly like the C `main` loop).
    pub fn filter_file(&mut self, data: &[u8], out: &mut Vec<u8>) {
        self.line = [0; OUTPUT_COLS + 1];
        self.line_under = [b' ' as u32; OUTPUT_COLS + 1];
        let chars = decode(data, self.utf8);
        self.colcrt(&chars, out);
    }

    fn is_wspace(&self, c: u32) -> bool {
        Col { utf8: self.utf8 }.is_wspace(c)
    }

    /// `trim_trailing_spaces()`: length after dropping trailing `iswspace`.
    fn trim_len(&self, s: &[u32]) -> usize {
        let mut end = s.len();
        while end > 0 && self.is_wspace(s[end - 1]) {
            end -= 1;
        }
        end
    }

    /// Emit cells `[0, len)` like `fputws` on a NUL-terminated buffer.
    fn put_wcs(&self, out: &mut Vec<u8>, s: &[u32], len: usize) {
        for &c in &s[..len] {
            put_char(out, c, self.utf8);
        }
    }

    /// `output_lines()`: print the text row, then the underline row when
    /// needed, with `print_nl`/`half_lines` newline bookkeeping.
    fn output_lines(&mut self, out: &mut Vec<u8>, col: usize) {
        // fputws stops at the first NUL cell
        let line_len = self
            .line
            .iter()
            .position(|&c| c == 0)
            .unwrap_or(self.line.len());
        let text_end = self.trim_len(&self.line[..line_len]);
        self.put_wcs(out, &self.line, text_end);
        if self.print_nl {
            out.push(b'\n');
        }
        if !self.half_lines && !self.no_underlining {
            self.print_nl = false;
        }
        self.line = [0; OUTPUT_COLS + 1];

        if self.need_line_under {
            self.need_line_under = false;
            // C writes line_under[col] = '\0', truncating at col
            let trunc = col.min(self.line_under.len());
            let uend = self.trim_len(&self.line_under[..trunc]);
            self.put_wcs(out, &self.line_under, uend);
            out.push(b'\n');
            self.line_under = [b' ' as u32; OUTPUT_COLS + 1];
        } else if self.half_lines && col > 0 {
            out.push(b'\n');
        }
    }

    /// `rubchars()`: erase `n` cells stepping back from `col`.
    fn rubchars(&mut self, mut col: usize, mut n: usize) -> usize {
        while n > 0 && col > 0 {
            self.line[col] = 0;
            self.line_under[col] = b' ' as u32;
            n -= 1;
            col -= 1;
        }
        col
    }

    /// `colcrt()`: the per-file scan loop. `col` mirrors the C `for`
    /// variable including its `col++` on every `continue`.
    fn colcrt(&mut self, chars: &[u32], out: &mut Vec<u8>) {
        self.print_nl = true;
        if self.half_lines {
            out.push(b'\n');
        }
        let mut idx = 0usize;
        let mut col: usize = 0;
        loop {
            if OUTPUT_COLS - 1 < col {
                // line full: emit, then discard input through '\n'
                self.output_lines(out, col);
                if idx < chars.len() && chars[idx] == b'\n' as u32 {
                    idx += 1;
                    col = 0;
                    continue;
                }
                if !self.seekable {
                    // ftell/fseek fail on pipes: C returns here
                    return;
                }
                loop {
                    if idx >= chars.len() {
                        return;
                    }
                    let c = chars[idx];
                    idx += 1;
                    if c == b'\n' as u32 {
                        break;
                    }
                }
                col = 0; // col = -1 then col++
                continue;
            }
            if idx >= chars.len() {
                // WEOF
                self.print_nl = false;
                self.output_lines(out, col);
                return;
            }
            let c = chars[idx];
            idx += 1;
            match c {
                0x1b => {
                    // ESC: read one more char; '8'/'7' rub out, rest drop
                    if idx >= chars.len() {
                        // C: `continue` runs col++, then getwc hits WEOF
                        col += 1;
                        self.print_nl = false;
                        self.output_lines(out, col);
                        return;
                    }
                    let e = chars[idx];
                    idx += 1;
                    if e == b'8' as u32 {
                        col = self.rubchars(col, 1);
                    } else if e == b'7' as u32 {
                        col = self.rubchars(col, 2);
                    }
                    col += 1; // for-loop col++ on continue
                    continue;
                }
                _ if c == b'\n' as u32 => {
                    self.output_lines(out, col);
                    col = 0; // col = -1 then col++
                    continue;
                }
                _ if c == b'\t' as u32 => {
                    while col % 8 != 0 && col < OUTPUT_COLS {
                        self.line[col] = b' ' as u32;
                        col += 1;
                    }
                    // C: col-- then continue -> col++ ; net unchanged
                    continue;
                }
                _ if c == b'_' as u32 => {
                    self.line[col] = b' ' as u32;
                    if !self.no_underlining {
                        self.need_line_under = true;
                        self.line_under[col] = b'-' as u32;
                    }
                }
                _ => {
                    if !(Col { utf8: self.utf8 }).is_wprint(c) {
                        // C: col-- then continue -> col++ ; char dropped
                        continue;
                    }
                    self.print_nl = true;
                    self.line[col] = c;
                }
            }
            col += 1;
        }
    }
}

/// Run colcrt over `data` (single input).
pub fn run(data: &[u8], no_underlining: bool, half_lines: bool, utf8: bool) -> Vec<u8> {
    let mut ctl = ColCrt::new(no_underlining, half_lines, utf8);
    let mut out = Vec::with_capacity(data.len() + 16);
    ctl.filter_file(data, &mut out);
    out
}
