//! Terminal output: colors (only on a TTY, honoring NO_COLOR), badges and aligned tables.

use std::io::IsTerminal;
use std::sync::OnceLock;

fn tty() -> bool {
    static T: OnceLock<bool> = OnceLock::new();
    *T.get_or_init(|| std::io::stdout().is_terminal() && std::env::var_os("NO_COLOR").is_none())
}

fn wrap(open: &str, s: &str) -> String {
    if tty() {
        format!("{open}{s}\x1b[0m")
    } else {
        s.to_string()
    }
}

pub fn bold(s: &str) -> String {
    wrap("\x1b[1m", s)
}
pub fn dim(s: &str) -> String {
    wrap("\x1b[2m", s)
}
pub fn red(s: &str) -> String {
    wrap("\x1b[31m", s)
}
pub fn green(s: &str) -> String {
    wrap("\x1b[32m", s)
}
pub fn yellow(s: &str) -> String {
    wrap("\x1b[33m", s)
}
pub fn cyan(s: &str) -> String {
    wrap("\x1b[36m", s)
}
pub fn otoro(s: &str) -> String {
    wrap("\x1b[38;5;211m", s)
}

pub fn status_badge(status: &str) -> String {
    let label = match status {
        "stale" => "要再確認",
        "accepted" => "承認",
        "candidate" => "候補",
        "rejected" => "却下",
        other => other,
    };
    let text = format!("[{label}]");
    match status {
        "accepted" | "ready" => green(&text),
        "candidate" | "analyzing" => cyan(&text),
        "rejected" | "unanalyzed" => dim(&text),
        "stale" | "outdated" => yellow(&text),
        "failed" | "unreachable" => red(&text),
        _ => text,
    }
}

pub fn kind_badge(kind: &str) -> String {
    dim(kind)
}

fn visible(s: &str) -> String {
    let mut out = String::new();
    let mut chars = s.chars().peekable();
    while let Some(c) = chars.next() {
        if c == '\x1b' && chars.peek() == Some(&'[') {
            chars.next();
            for d in chars.by_ref() {
                if d == 'm' {
                    break;
                }
            }
            continue;
        }
        out.push(c);
    }
    out
}

fn width(s: &str) -> usize {
    visible(s)
        .chars()
        .map(|ch| {
            let c = ch as u32;
            let wide = (0x1100..=0x115f).contains(&c)
                || (0x2e80..=0xa4cf).contains(&c)
                || (0xac00..=0xd7a3).contains(&c)
                || (0xf900..=0xfaff).contains(&c)
                || (0xfe30..=0xfe4f).contains(&c)
                || (0xff00..=0xff60).contains(&c)
                || (0xffe0..=0xffe6).contains(&c);
            if wide {
                2
            } else {
                1
            }
        })
        .sum()
}

pub fn table(headers: &[&str], rows: &[Vec<String>]) -> String {
    let widths: Vec<usize> =
        headers.iter().enumerate().map(|(i, h)| rows.iter().map(|r| r.get(i).map(|c| width(c)).unwrap_or(0)).max().unwrap_or(0).max(width(h))).collect();
    let line = |cells: &[String]| -> String {
        cells
            .iter()
            .enumerate()
            .map(|(i, c)| format!("{c}{}", " ".repeat(widths[i].saturating_sub(width(c)))))
            .collect::<Vec<_>>()
            .join("  ")
            .trim_end()
            .to_string()
    };
    let head: Vec<String> = headers.iter().map(|h| h.to_string()).collect();
    let mut out = vec![dim(&line(&head))];
    out.extend(rows.iter().map(|r| line(r)));
    out.join("\n")
}
