//! Local font files: the directories `FANTA_FONT_DIRS` names, and the
//! `fonts/` folder of an open project (spec 0015 R7).
//!
//! `FANTA_FONT_DIRS=/path/to/fonts[:/another/path]` registers every supported
//! font file in those directories under its embedded family name, so a
//! fidelity run can use fonts that are not installed. Project fonts go into
//! one registry for the whole process instead, because every thread lays out
//! text with its own resolver: each resolver applies the faces registered
//! since it last looked, before it next resolves a family.

use std::{
    collections::BTreeMap,
    env, fs, io,
    path::{Path, PathBuf},
    sync::{
        Mutex, PoisonError,
        atomic::{AtomicUsize, Ordering},
    },
};

use skia_safe::{Data, FontMgr, Typeface, textlayout::TypefaceFontProvider};

use super::resolver::collection_face_count;

const ENV_FONT_DIRS: &str = "FANTA_FONT_DIRS";

/// Project font files come from whoever wrote the project, so they are
/// untrusted input to the font parser: refuse anything larger than a real
/// font file.
const MAX_PROJECT_FONT_BYTES: u64 = 32 * 1024 * 1024;

/// A collection header can claim far more faces than any real collection
/// holds; each decoded face costs memory.
const MAX_COLLECTION_FACES: u32 = 256;

pub(super) fn register_external_font_dirs(
    provider: &mut TypefaceFontProvider,
    mgr: &FontMgr,
) -> usize {
    let Some(raw_dirs) = env::var_os(ENV_FONT_DIRS) else {
        return 0;
    };
    if raw_dirs.is_empty() {
        return 0;
    }

    let mut registered = 0;
    for dir in env::split_paths(&raw_dirs) {
        let Ok(paths) = font_files(&dir) else {
            continue;
        };
        for path in paths {
            let Ok(bytes) = fs::read(&path) else {
                continue;
            };
            for face in decode_faces(mgr, &Data::new_copy(&bytes)) {
                provider.register_typeface(face, None);
                registered += 1;
            }
        }
    }
    registered
}

/// Every supported font file directly in `dir`, sorted. Links are followed.
fn font_files(dir: &Path) -> io::Result<Vec<PathBuf>> {
    let mut paths = fs::read_dir(dir)?
        .filter_map(Result::ok)
        .map(|entry| entry.path())
        .filter(|path| path.is_file() && is_supported_font(path))
        .collect::<Vec<_>>();
    paths.sort();
    Ok(paths)
}

/// The faces of a font file, or of each font in a collection, in index order.
fn decode_faces(mgr: &FontMgr, data: &Data) -> Vec<Typeface> {
    let count = collection_face_count(data.as_bytes())
        .unwrap_or(0)
        .min(MAX_COLLECTION_FACES);
    // A header can also list offsets the file does not hold, so the first
    // index that does not decode ends the collection.
    (0..count)
        .map_while(|index| mgr.new_from_data(data.clone(), Some(index)))
        .collect()
}

fn is_supported_font(path: &Path) -> bool {
    matches!(
        path.extension()
            .and_then(|ext| ext.to_str())
            .map(str::to_ascii_lowercase)
            .as_deref(),
        Some("ttf" | "otf" | "ttc" | "otc")
    )
}

/// What [`register_project_fonts`] made of a project's `fonts/` folder.
/// Paths are relative to the project root, with `/` separators.
#[derive(Debug, Default)]
pub struct ProjectFontReport {
    /// Each family the folder provides, with the first file (in path order)
    /// that provides it.
    pub families: BTreeMap<String, String>,
    /// Each file or folder that is not used, with the reason.
    pub unused: Vec<(String, String)>,
}

/// One face a project registered for the whole process.
struct ProjectFace {
    family: String,
    /// The canonical root of the project that registered the face.
    project: PathBuf,
    /// The file's bytes and the face's index in it, which recognise the same
    /// face when a project opens again.
    bytes: Data,
    index: usize,
    typeface: Typeface,
}

static PROJECT_FACES: Mutex<Vec<ProjectFace>> = Mutex::new(Vec::new());
/// The length of [`PROJECT_FACES`], read on the layout path without its lock.
static PROJECT_FACE_COUNT: AtomicUsize = AtomicUsize::new(0);

/// Register every `.ttf`, `.otf`, `.ttc` and `.otc` file under the `fonts/`
/// folder of the project at `root`, in subfolders too, for text laid out
/// anywhere in this process (spec 0015 R7). Registered faces are probed
/// before installed fonts, so they win over an installed family of the same
/// name.
///
/// A family belongs to the first project that registers it. A different file
/// for that family in another project is listed in
/// [`unused`](ProjectFontReport::unused) and not loaded, and so is a link to a
/// file outside the project, a file over 32 MiB and a file that does not
/// decode. Opening the same project again registers nothing new.
pub fn register_project_fonts(root: &Path) -> ProjectFontReport {
    let mut report = ProjectFontReport::default();
    let root = match root.canonicalize() {
        Ok(root) => root,
        Err(error) => {
            report.unused.push(("fonts".to_owned(), error.to_string()));
            return report;
        }
    };
    let files = project_font_files(&root, &mut report);
    if files.is_empty() {
        return report;
    }
    let mgr = FontMgr::default();
    for path in files {
        let file = project_path(&root, &path);
        let (bytes, faces) = match read_project_font(&root, &path, &mgr) {
            Ok(font) => font,
            Err(reason) => {
                report.unused.push((file, reason));
                continue;
            }
        };
        let mut registered = PROJECT_FACES.lock().unwrap_or_else(PoisonError::into_inner);
        for (index, typeface) in faces.into_iter().enumerate() {
            let family = typeface.family_name();
            let registered_before = registered.iter().any(|face| {
                face.family == family
                    && face.index == index
                    && face.bytes.as_bytes() == bytes.as_bytes()
            });
            if !registered_before {
                if registered
                    .iter()
                    .any(|face| face.family == family && face.project != root)
                {
                    report.unused.push((
                        file.clone(),
                        format!(
                            "another project registered a different file for {family} first, \
                             and text in {family} uses that one"
                        ),
                    ));
                    continue;
                }
                registered.push(ProjectFace {
                    family: family.clone(),
                    project: root.clone(),
                    bytes: bytes.clone(),
                    index,
                    typeface,
                });
            }
            report
                .families
                .entry(family)
                .or_insert_with(|| file.clone());
        }
        PROJECT_FACE_COUNT.store(registered.len(), Ordering::Release);
    }
    report
}

/// The supported font files under `<root>/fonts`, sorted by path. Linked
/// folders are not entered: they can lead out of the project or into a loop.
fn project_font_files(root: &Path, report: &mut ProjectFontReport) -> Vec<PathBuf> {
    let mut files = Vec::new();
    let mut directories = vec![root.join("fonts")];
    while let Some(directory) = directories.pop() {
        match font_files(&directory) {
            Ok(found) => files.extend(found),
            Err(error) if error.kind() == io::ErrorKind::NotFound => continue,
            Err(error) => {
                report
                    .unused
                    .push((project_path(root, &directory), error.to_string()));
                continue;
            }
        }
        directories.extend(
            fs::read_dir(&directory)
                .into_iter()
                .flatten()
                .filter_map(Result::ok)
                .filter(|entry| entry.file_type().is_ok_and(|kind| kind.is_dir()))
                .map(|entry| entry.path()),
        );
    }
    files.sort();
    files
}

/// The bytes and faces of the font file at `path`, or why it is not used.
fn read_project_font(
    root: &Path,
    path: &Path,
    mgr: &FontMgr,
) -> Result<(Data, Vec<Typeface>), String> {
    let resolved = path.canonicalize().map_err(|error| error.to_string())?;
    if !resolved.starts_with(root) {
        return Err("it links to a file outside the project".to_owned());
    }
    let size = fs::metadata(&resolved)
        .map_err(|error| error.to_string())?
        .len();
    if size > MAX_PROJECT_FONT_BYTES {
        return Err("it is larger than 32 MiB".to_owned());
    }
    let bytes = Data::new_copy(&fs::read(&resolved).map_err(|error| error.to_string())?);
    let faces = decode_faces(mgr, &bytes);
    if faces.is_empty() {
        return Err("it is not a font file Fanta can read".to_owned());
    }
    Ok((bytes, faces))
}

fn project_path(root: &Path, path: &Path) -> String {
    path.strip_prefix(root)
        .unwrap_or(path)
        .components()
        .map(|component| component.as_os_str().to_string_lossy())
        .collect::<Vec<_>>()
        .join("/")
}

/// How many faces projects have registered in this process. It only grows.
pub(super) fn project_face_count() -> usize {
    PROJECT_FACE_COUNT.load(Ordering::Acquire)
}

/// Register into `provider` the project faces after the first `applied`, and
/// record that it now holds them all. The registry's lock keeps two clones of
/// one provider from registering a face twice.
pub(super) fn apply_project_faces(provider: &mut TypefaceFontProvider, applied: &AtomicUsize) {
    let registered = PROJECT_FACES.lock().unwrap_or_else(PoisonError::into_inner);
    for face in registered.iter().skip(applied.load(Ordering::Acquire)) {
        provider.register_typeface(face.typeface.clone(), None);
    }
    applied.store(registered.len(), Ordering::Release);
}
