//! Check a list of references without a database or access to the user's spec.
#[path = "../src/ids.rs"]
mod ids;
fn analyze(input: &str) -> String {
    let mut seen = std::collections::HashSet::new();
    let mut lines = Vec::new();
    for id in input
        .split(|c: char| c == ',' || c.is_whitespace())
        .filter(|s| !s.is_empty())
    {
        let (kind, key) = if let Ok((area, n)) = ids::split_requirement_id(id) {
            ("requirement", ids::requirement_id(&area, n))
        } else if let Ok((prefix, n)) = ids::split_decision_id(id) {
            (
                if prefix == 'D' { "decision" } else { "question" },
                ids::decision_id(prefix, n),
            )
        } else if ids::check_milestone_id(id).is_ok() {
            ("milestone", id.to_owned())
        } else {
            lines.push(format!("{id}  invalid ID"));
            continue;
        };
        let duplicate = if seen.insert(key.clone()) { "" } else { " (duplicate)" };
        lines.push(format!("{key}  {kind}{duplicate}"));
    }
    if lines.is_empty() {
        return "Enter at least one ID.".into();
    }
    lines.join("\n")
}
use std::cell::RefCell;
thread_local! { static DATA: RefCell<Vec<u8>> = const { RefCell::new(Vec::new()) }; }

// SAFETY: the four names are unique in this standalone module. The host
// exchanges bounded bytes by value and never supplies a pointer.
#[unsafe(no_mangle)]
pub extern "C" fn clear() {
    DATA.with_borrow_mut(Vec::clear);
}

#[unsafe(no_mangle)]
pub extern "C" fn push(byte: u32) {
    DATA.with_borrow_mut(|b| {
        if b.len() <= 4096 {
            b.push(byte as u8);
        }
    });
}

#[unsafe(no_mangle)]
pub extern "C" fn run() -> u32 {
    DATA.with_borrow_mut(|b| {
        let output = match std::str::from_utf8(b) {
            Ok(input) if input.len() <= 4096 => analyze(input),
            _ => "Use up to 4096 UTF-8 bytes.".into(),
        };
        *b = output.into_bytes();
        b.len() as u32
    })
}

#[unsafe(no_mangle)]
pub extern "C" fn get(index: u32) -> u32 {
    DATA.with_borrow(|b| b.get(index as usize).copied().unwrap_or(0) as u32)
}
