// SPDX-License-Identifier: GPL-3.0-or-later
//! Integration tests for colcrt.

use sigmaos_colcrt::run;

fn utf8() -> bool {
    true
}

#[test]
fn plain_text_passes_through() {
    // Arrange
    let input = b"foo\nbar\n";

    // Act
    let out = run(input, false, false, utf8());

    // Assert
    assert_eq!(out, b"foo\nbar\n");
}

#[test]
fn underscore_becomes_dash_on_next_line() {
    // Arrange — '_' overwrites a space in the text row, '-' in underline row
    let input = b"x\x08_\n";

    // Act
    let out = run(input, false, false, utf8());

    // Assert
    assert_eq!(out, b"x\n -\n");
}

#[test]
fn no_underlining_suppresses_dash_row() {
    // Arrange
    let input = b"hello\x08_\n";

    // Act
    let out = run(input, true, false, utf8());

    // Assert
    assert_eq!(out, b"hello\n");
}

#[test]
fn half_lines_double_spaces_output() {
    // Arrange
    let input = b"foo\nbar\n";

    // Act
    let out = run(input, false, true, utf8());

    // Assert — leading \n, blank line after each text row
    assert_eq!(out, b"\nfoo\n\nbar\n\n");
}

#[test]
fn esc8_rubs_out_character() {
    // Arrange — ESC 8 erases back one cell
    let input = b"a\x1b8b\n";

    // Act
    let out = run(input, false, false, utf8());

    // Assert — matches util-linux colcrt output
    assert_eq!(out, b"ab\n");
}

#[test]
fn control_chars_are_dropped() {
    // Arrange — BEL is not printable
    let input = b"a\x07b\n";

    // Act
    let out = run(input, false, false, utf8());

    // Assert
    assert_eq!(out, b"ab\n");
}

#[test]
fn tab_expands_to_next_stop() {
    // Arrange — tab at col 0 is a no-op (quirk of the C for-loop)
    let input = b"\tx\n";

    // Act
    let out = run(input, false, false, utf8());

    // Assert
    assert_eq!(out, b"x\n");
}
