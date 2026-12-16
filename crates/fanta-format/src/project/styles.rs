//! The stylesheet beside a design's source (spec 0017): `page.fss` next to
//! `page.fnx`. Everything above the files works on the two joined in one text
//! (`fanta_fnx::join_styles`).

use std::path::Path;

use super::layout::{MASTER_FNX, MASTER_FSS, PAGE_FNX, PAGE_FSS};
use crate::error::{FormatError, Result};

pub(crate) fn styles_name(fnx_name: &str) -> Option<&'static str> {
    match fnx_name {
        PAGE_FNX => Some(PAGE_FSS),
        MASTER_FNX => Some(MASTER_FSS),
        _ => None,
    }
}

/// A design's source with the stylesheet it imports, if it imports one.
pub(crate) fn joined(
    fnx_path: &Path,
    source: String,
    read: impl FnOnce(&Path) -> std::io::Result<String>,
) -> Result<String> {
    let Some(name) = fnx_path
        .file_name()
        .and_then(|name| name.to_str())
        .and_then(styles_name)
    else {
        return Ok(source);
    };
    if !fanta_fnx::imports_styles(&source, name) {
        return Ok(source);
    }
    let path = fnx_path.with_file_name(name);
    let styles = read(&path).map_err(|error| {
        FormatError::InvalidProjectTree(format!("{} imports {name}: {error}", fnx_path.display()))
    })?;
    // Windows checkouts of git end lines with CRLF.
    let styles = styles.replace("\r\n", "\n");
    fanta_fnx::check_styles(&styles)
        .map_err(|error| FormatError::InvalidProjectTree(format!("{}: {error}", path.display())))?;
    fanta_fnx::join_styles(&source, &styles).map_err(|error| {
        FormatError::InvalidProjectTree(format!("{}: {error}", fnx_path.display()))
    })
}

/// The files a joined text is written as: the source, and its stylesheet if
/// it has one.
pub(crate) fn separated(fnx_name: &str, joined: Vec<u8>) -> Result<(Vec<u8>, Option<Vec<u8>>)> {
    let Some(name) = styles_name(fnx_name) else {
        return Ok((joined, None));
    };
    let text = match String::from_utf8(joined) {
        Ok(text) => text,
        Err(error) => return Ok((error.into_bytes(), None)),
    };
    let parts = fanta_fnx::split_styles(&text, name)
        .map_err(|error| FormatError::InvalidProjectTree(format!("{fnx_name}: {error}")))?;
    Ok(match parts {
        Some((source, styles)) => (source.into_bytes(), Some(styles.into_bytes())),
        None => (fanta_fnx::without_styles(&text, name).into_bytes(), None),
    })
}
