// SPDX-License-Identifier: GPL-3.0-or-later
//! colcrt — thin CLI entry point.
//!
//! The library lives in `src/lib.rs`; this binary wires argv parsing,
//! locale detection and file/stdin input.

#![forbid(unsafe_code)]

use sigmaos_colcrt::ColCrt;
use std::env;
use std::fs;
use std::io::{self, Read, Write};

const USAGE: &str = "\nUsage:\n colcrt [options] [<file>...]\n\nFilter nroff output for CRT previewing.\n\nOptions:\n -,  --no-underlining    suppress all underlining\n -2, --half-lines        print all half-lines\n\n -h, --help              display this help\n -V, --version           display version\n\nFor more details see colcrt(1).\n";

const VERSION: &str = "colcrt from util-linux 2.39.3\n";

/// Detect a UTF-8 locale the way libc `setlocale` would: `locale charmap`
/// performs the same setlocale resolution; the env-name check is the
/// fallback.
fn is_utf8_locale() -> bool {
    if let Ok(out) = std::process::Command::new("locale").arg("charmap").output() {
        if out.status.success() {
            let s = String::from_utf8_lossy(&out.stdout).to_ascii_lowercase();
            return s.contains("utf-8") || s.contains("utf8");
        }
    }
    for var in ["LC_ALL", "LC_CTYPE", "LANG"] {
        if let Ok(v) = env::var(var) {
            if !v.is_empty() {
                let l = v.to_ascii_lowercase();
                return l.contains("utf-8") || l.contains("utf8");
            }
        }
    }
    false
}

/// `strerror(3)` text for an `io::Error`, without Rust's "(os error N)".
fn io_errmsg(e: &io::Error) -> String {
    let s = e.to_string();
    if let Some(idx) = s.rfind(" (os error ") {
        s[..idx].to_string()
    } else {
        s
    }
}

fn opt_error(msg: &str) -> ! {
    eprintln!("{}", msg);
    eprintln!("Try 'colcrt --help' for more information.");
    std::process::exit(1);
}

fn main() {
    let mut args: Vec<String> = env::args().skip(1).collect();

    // Lonely "-" arguments are removed up front and mean --no-underlining.
    let mut no_underlining = false;
    let mut i = 0;
    while i < args.len() {
        if args[i] == "-" {
            no_underlining = true;
            args.remove(i);
        } else {
            i += 1;
        }
    }

    let mut half_lines = false;
    let mut files: Vec<String> = Vec::new();
    let mut options_done = false;
    i = 0;
    while i < args.len() {
        let a = &args[i];
        if options_done || a == "-" || !a.starts_with('-') {
            files.push(a.clone());
        } else if a == "--" {
            options_done = true;
        } else if let Some(long) = a.strip_prefix("--") {
            match long {
                "no-underlining" => no_underlining = true,
                "half-lines" => half_lines = true,
                "help" => {
                    print!("{}", USAGE);
                    return;
                }
                "version" => {
                    print!("{}", VERSION);
                    return;
                }
                _ => opt_error(&format!("colcrt: unrecognized option '--{}'", long)),
            }
        } else {
            // short options "2Vh": every char is examined in order
            for c in a[1..].chars() {
                match c {
                    '2' => half_lines = true,
                    'V' => {
                        print!("{}", VERSION);
                        return;
                    }
                    'h' => {
                        print!("{}", USAGE);
                        return;
                    }
                    _ => opt_error(&format!("colcrt: invalid option -- '{}'", c)),
                }
            }
        }
        i += 1;
    }

    let utf8 = is_utf8_locale();
    let mut ctl = ColCrt::new(no_underlining, half_lines, utf8);
    let stdout = io::stdout();
    let mut out = stdout.lock();

    if files.is_empty() {
        // ftell/fseek fail on pipes and sockets: the C skip loop then
        // stops at the first >132-column line instead of skipping it.
        let seekable = std::fs::read_link("/proc/self/fd/0")
            .map(|t| {
                let s = t.to_string_lossy();
                !(s.starts_with("pipe:") || s.starts_with("socket:"))
            })
            .unwrap_or(true);
        ctl.set_seekable(seekable);
        let mut data = Vec::new();
        if let Err(e) = io::stdin().read_to_end(&mut data) {
            eprintln!("colcrt: {}", io_errmsg(&e));
            std::process::exit(1);
        }
        let mut buf = Vec::new();
        ctl.filter_file(&data, &mut buf);
        let _ = out.write_all(&buf);
        return;
    }

    for f in &files {
        let data = match fs::read(f) {
            Ok(d) => d,
            Err(e) => {
                eprintln!("colcrt: cannot open {}: {}", f, io_errmsg(&e));
                std::process::exit(1);
            }
        };
        let mut buf = Vec::new();
        ctl.filter_file(&data, &mut buf);
        let _ = out.write_all(&buf);
    }
}
