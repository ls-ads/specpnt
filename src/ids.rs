use anyhow::{Result, bail};

/// An area code: two to eight capital letters.
pub fn check_area_code(code: &str) -> Result<()> {
    if (2..=8).contains(&code.len()) && code.bytes().all(|b| b.is_ascii_uppercase()) {
        Ok(())
    } else {
        bail!("`{code}` is not an area code: two to eight capital letters, such as SAFE")
    }
}

/// The area and number of `AREA-NNN`.
pub fn split_requirement_id(id: &str) -> Result<(String, u32)> {
    let Some((area, number)) = id.split_once('-') else {
        bail!("`{id}` is not a requirement ID such as SAFE-003")
    };
    check_area_code(area)?;
    if number.len() < 3 || !number.bytes().all(|b| b.is_ascii_digit()) {
        bail!("`{id}` is not a requirement ID such as SAFE-003")
    }
    Ok((area.to_string(), number.parse()?))
}

pub fn requirement_id(area: &str, number: u32) -> String {
    format!("{area}-{number:03}")
}

/// The prefix (`D` or `Q`) and number of a decision ID.
pub fn split_decision_id(id: &str) -> Result<(char, u32)> {
    let mut chars = id.chars();
    let prefix = chars.next().unwrap_or(' ');
    let rest = chars.as_str();
    if !matches!(prefix, 'D' | 'Q')
        || !rest.starts_with('-')
        || rest.len() < 4
        || !rest[1..].bytes().all(|b| b.is_ascii_digit())
    {
        bail!("`{id}` is not a decision ID such as D-012 (or Q-003 for a question)")
    }
    Ok((prefix, rest[1..].parse()?))
}

pub fn decision_id(prefix: char, number: u32) -> String {
    format!("{prefix}-{number:03}")
}

/// A milestone ID: `M` and a number, such as `M0` or `M12`.
pub fn check_milestone_id(id: &str) -> Result<()> {
    if id.len() >= 2 && id.starts_with('M') && id[1..].bytes().all(|b| b.is_ascii_digit()) {
        Ok(())
    } else {
        bail!("`{id}` is not a milestone ID such as M0")
    }
}
