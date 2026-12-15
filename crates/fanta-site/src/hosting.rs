//! A password-protected site (`fanta-site --basic-auth`, ADR 0039): the site
//! goes into `public/`, and beside it the files that make each host ask for
//! the password before serving it. The password is the host's
//! `FANTA_SITE_PASSWORD` secret and is never part of the export.

use std::path::{Path, PathBuf};

use crate::{SiteError, create_directory, refuse_links, write};

/// The folder, inside the output, that holds the site itself.
pub const SITE_DIRECTORY: &str = "public";

/// The shared password check. Beside `public/` it marks an earlier protected
/// export, so a re-export never replaces another project's `package.json` or
/// `README.md` just because that project also has a `public/` folder.
const CHECK_FILE: &str = "site-auth.mjs";

/// The files written beside `public/`. A re-export rewrites these and nothing
/// else, so a host's link state (`.vercel/`, `.netlify/`, `.wrangler/`) stays.
const HOSTING_FILES: [(&str, &str); 9] = [
    (CHECK_FILE, include_str!("../assets/hosting/site-auth.mjs")),
    (
        "middleware.js",
        include_str!("../assets/hosting/middleware.js"),
    ),
    (
        "package.json",
        include_str!("../assets/hosting/package.json"),
    ),
    ("vercel.json", include_str!("../assets/hosting/vercel.json")),
    (
        "functions/_middleware.js",
        include_str!("../assets/hosting/functions/_middleware.js"),
    ),
    (
        "netlify/edge-functions/fanta-auth.js",
        include_str!("../assets/hosting/netlify/edge-functions/fanta-auth.js"),
    ),
    (
        "netlify.toml",
        include_str!("../assets/hosting/netlify.toml"),
    ),
    ("serve.mjs", include_str!("../assets/hosting/serve.mjs")),
    ("README.md", include_str!("../assets/hosting/README.md")),
];

/// The `public/` folder to export the site into. `output` must be missing,
/// empty or an earlier protected export (`public/` beside `site-auth.mjs`),
/// with no link where the export writes, checked before anything is written.
pub fn site_directory(output: &Path) -> Result<PathBuf, SiteError> {
    refuse_links(output, Path::new(SITE_DIRECTORY))?;
    refuse_hosting_links(output)?;
    let site = output.join(SITE_DIRECTORY);
    let occupied = match std::fs::read_dir(output) {
        Ok(mut entries) => entries.next().is_some(),
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => false,
        Err(source) => {
            return Err(SiteError::Io {
                path: output.to_owned(),
                source,
            });
        }
    };
    if occupied && !(site.is_dir() && output.join(CHECK_FILE).is_file()) {
        return Err(SiteError::OccupiedProtectedOutput(output.to_owned()));
    }
    Ok(site)
}

/// Write the host adapters, the local preview server and the README that
/// explains them beside `public/`.
pub fn write_hosting_files(output: &Path) -> Result<(), SiteError> {
    refuse_hosting_links(output)?;
    for (name, contents) in HOSTING_FILES {
        let path = output.join(name);
        if let Some(parent) = path.parent() {
            create_directory(parent)?;
        }
        write(&path, contents.as_bytes())?;
    }
    Ok(())
}

fn refuse_hosting_links(output: &Path) -> Result<(), SiteError> {
    for (name, _) in HOSTING_FILES {
        refuse_links(output, Path::new(name))?;
    }
    Ok(())
}
