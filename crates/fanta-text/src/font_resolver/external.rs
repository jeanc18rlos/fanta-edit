//! Local font files: the directories `FANTA_FONT_DIRS` names, and the
//! `fonts/` folder of an open project (spec 0015 R7).
//!
//! `FANTA_FONT_DIRS=/path/to/fonts[:/another/path]` registers every supported
//! font file in those directories under its embedded family name, so a
//! fidelity run can use fonts that are not installed. Project fonts go into
//! one registry for the whole process instead, because every thread lays out
//! text with its own resolver: each resolver rebuilds its copy of the
//! registered faces when they changed, before it next resolves a family. A
//! project's faces leave the registry when the [`ProjectFonts`] its opening
//! returned drops. A host with projects from different callers open at once
//! reads each project's fonts for an engine of its own instead
//! ([`ProjectFonts::read`]), which the registry never reaches.

use std::{
    collections::{BTreeMap, HashMap},
    env, fs, io,
    path::{Path, PathBuf},
    sync::{
        Mutex, MutexGuard, PoisonError,
        atomic::{AtomicU64, Ordering},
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

/// The fonts of an open project: registered for text laid out anywhere in
/// this process until this value drops ([`register_project_fonts`]), or read
/// for the text of one layout engine ([`ProjectFonts::read`]).
#[must_use = "the project's fonts are unregistered when this value drops"]
#[derive(Debug)]
pub struct ProjectFonts {
    /// What the project's `fonts/` folder provides, and what in it is not used.
    pub report: ProjectFontReport,
    /// The registration this value removes when it drops.
    registration: Option<u64>,
    /// The faces [`ProjectFonts::read`] read, which no registration holds.
    faces: Vec<Typeface>,
}

impl ProjectFonts {
    /// The fonts of the project at `root`, read as [`register_project_fonts`]
    /// reads them but not registered: only text laid out by an engine built
    /// from them ([`crate::LayoutEngine::with_project_fonts`]) uses them. For
    /// a host with projects from different callers open at once, where a
    /// registration would reach the other projects' text (spec 0015 Q3).
    pub fn read(root: &Path) -> Self {
        let mut report = ProjectFontReport::default();
        let mut faces = Vec::new();
        if let Some((_, decoded)) = decode_project_fonts(root, &mut report.unused) {
            for (file, _, typefaces) in decoded {
                for typeface in typefaces {
                    report
                        .families
                        .entry(typeface.family_name())
                        .or_insert_with(|| file.clone());
                    faces.push(typeface);
                }
            }
        }
        Self {
            report,
            registration: None,
            faces,
        }
    }

    pub(super) fn faces(&self) -> &[Typeface] {
        &self.faces
    }
}

impl Drop for ProjectFonts {
    fn drop(&mut self) {
        let Some(id) = self.registration else {
            if !self.faces.is_empty() {
                self.faces.clear();
                // A glyph cache entry holds its typeface, and with it the font
                // file's bytes, until the cache is purged.
                skia_safe::graphics::purge_font_cache();
            }
            return;
        };
        let mut registry = lock_registry();
        let Some(position) = registry
            .registrations
            .iter()
            .position(|registration| registration.id == id)
        else {
            return;
        };
        let removed = registry.registrations.remove(position);
        registry.publish();
        let freed = removed
            .faces
            .iter()
            .any(|face| !registry.holds(&face.typeface));
        drop(registry);
        if freed {
            // A glyph cache entry holds its typeface, and with it the font
            // file's bytes, until the cache is purged.
            skia_safe::graphics::purge_font_cache();
        }
    }
}

/// A face read from a project's `fonts/` folder.
#[derive(Clone)]
struct ProjectFace {
    family: String,
    /// The file's bytes and the face's index in it, which recognise the same
    /// face in another registration.
    bytes: Data,
    index: usize,
    typeface: Typeface,
}

/// The faces one opening of a project read.
struct Registration {
    id: u64,
    /// The project's canonical root.
    root: PathBuf,
    faces: Vec<ProjectFace>,
}

struct Registry {
    /// The live registrations: one project's together with its newest last,
    /// and the projects in the order they first registered.
    registrations: Vec<Registration>,
    next_id: u64,
    /// The faces text uses, as [`Registry::publish`] last chose them.
    active: Vec<Typeface>,
}

static REGISTRY: Mutex<Registry> = Mutex::new(Registry {
    registrations: Vec::new(),
    next_id: 0,
    active: Vec::new(),
});
/// Advances whenever the faces text uses change. Read on the layout path
/// without the registry's lock.
static GENERATION: AtomicU64 = AtomicU64::new(0);

fn lock_registry() -> MutexGuard<'static, Registry> {
    REGISTRY.lock().unwrap_or_else(PoisonError::into_inner)
}

impl Registry {
    /// Choose the faces text uses, and advance the generation when they
    /// change. A project's newest registration replaces its older ones, and a
    /// family belongs to the open project that registered it first.
    fn publish(&mut self) {
        let mut owners: HashMap<&str, &PathBuf> = HashMap::new();
        let mut active = Vec::new();
        for (position, registration) in self.registrations.iter().enumerate() {
            if self
                .registrations
                .get(position + 1)
                .is_some_and(|next| next.root == registration.root)
            {
                continue;
            }
            for face in &registration.faces {
                if *owners
                    .entry(face.family.as_str())
                    .or_insert(&registration.root)
                    == &registration.root
                {
                    active.push(face.typeface.clone());
                }
            }
        }
        let unchanged = active.len() == self.active.len()
            && active
                .iter()
                .zip(&self.active)
                .all(|(new, old)| new.unique_id() == old.unique_id());
        if !unchanged {
            self.active = active;
            GENERATION.fetch_add(1, Ordering::AcqRel);
        }
    }

    /// Whether a live registration holds `typeface`.
    fn holds(&self, typeface: &Typeface) -> bool {
        self.registrations
            .iter()
            .flat_map(|registration| &registration.faces)
            .any(|face| face.typeface.unique_id() == typeface.unique_id())
    }
}

/// Register every `.ttf`, `.otf`, `.ttc` and `.otc` file under the `fonts/`
/// folder of the project at `root`, in subfolders too, for text laid out
/// anywhere in this process (spec 0015 R7), until the returned value drops.
/// Project faces are probed before installed fonts, so they win over an
/// installed family of the same name.
///
/// A family belongs to the first open project that registers it. A different
/// file for that family in another project is listed in
/// [`unused`](ProjectFontReport::unused), and text uses it only once the
/// first project closes. A linked folder, a link to a file outside the
/// project, a file over 32 MiB and a file that does not decode are listed
/// too, and never loaded. Opening a project again replaces its earlier
/// registration.
pub fn register_project_fonts(root: &Path) -> ProjectFonts {
    let mut report = ProjectFontReport::default();
    let Some((root, decoded)) = decode_project_fonts(root, &mut report.unused) else {
        return ProjectFonts {
            report,
            registration: None,
            faces: Vec::new(),
        };
    };

    let mut registry = lock_registry();
    let mut faces = Vec::new();
    for (file, bytes, typefaces) in decoded {
        for (index, typeface) in typefaces.into_iter().enumerate() {
            // A face another registration holds is shared, so that it stays
            // one face to every resolver and its bytes are held once.
            let known = registry
                .registrations
                .iter()
                .flat_map(|registration| &registration.faces)
                .find(|face| face.index == index && face.bytes.as_bytes() == bytes.as_bytes())
                .cloned();
            let face = known.unwrap_or_else(|| ProjectFace {
                family: typeface.family_name(),
                bytes: bytes.clone(),
                index,
                typeface,
            });
            faces.push((file.clone(), face));
        }
    }
    let id = registry.next_id;
    registry.next_id += 1;
    let position = registry
        .registrations
        .iter()
        .rposition(|registration| registration.root == root)
        .map_or(registry.registrations.len(), |position| position + 1);
    registry.registrations.insert(
        position,
        Registration {
            id,
            root,
            faces: faces.iter().map(|(_, face)| face.clone()).collect(),
        },
    );
    registry.publish();
    for (file, face) in faces {
        let family = face.family;
        if registry
            .active
            .iter()
            .any(|active| active.unique_id() == face.typeface.unique_id())
        {
            report.families.entry(family).or_insert(file);
            continue;
        }
        let refused = (
            file,
            format!(
                "another open project registered a different file for {family} first, \
                 and text in {family} uses that one"
            ),
        );
        if !report.unused.contains(&refused) {
            report.unused.push(refused);
        }
    }
    ProjectFonts {
        report,
        registration: Some(id),
        faces: Vec::new(),
    }
}

/// The font files [`register_project_fonts`] reads from the project at
/// `root`, by the same rules, without registering them: each file whose
/// faces decode, with its path relative to the project root and its bytes,
/// in path order, then each file or folder left out with the reason.
pub fn read_project_fonts(root: &Path) -> (Vec<(String, Vec<u8>)>, Vec<(String, String)>) {
    let mut unused = Vec::new();
    let files = decode_project_fonts(root, &mut unused)
        .map(|(_, decoded)| {
            decoded
                .into_iter()
                .map(|(file, bytes, _)| (file, bytes.as_bytes().to_vec()))
                .collect()
        })
        .unwrap_or_default();
    (files, unused)
}

/// The canonical root of the project at `root` and the font files under its
/// `fonts/` folder whose faces decode, each with its project path, bytes and
/// faces. What is left out goes into `unused`; `None` when `root` does not
/// resolve.
fn decode_project_fonts(
    root: &Path,
    unused: &mut Vec<(String, String)>,
) -> Option<(PathBuf, Vec<(String, Data, Vec<Typeface>)>)> {
    let root = match root.canonicalize() {
        Ok(root) => root,
        Err(error) => {
            unused.push(("fonts".to_owned(), error.to_string()));
            return None;
        }
    };
    let files = project_font_files(&root, unused);
    let mut decoded = Vec::new();
    if !files.is_empty() {
        let mgr = FontMgr::default();
        for path in files {
            let file = project_path(&root, &path);
            match read_project_font(&root, &path, &mgr) {
                Ok((bytes, faces)) => decoded.push((file, bytes, faces)),
                Err(reason) => unused.push((file, reason)),
            }
        }
    }
    Some((root, decoded))
}

/// Why a linked folder in `fonts/`, or a linked `fonts`, is not used.
const LINKED_FOLDER: &str = "it is a link, and linked folders are not followed";

/// The supported font files under `<root>/fonts`, sorted by path. A linked
/// folder, `fonts` itself included, is reported and not entered: it can lead
/// out of the project or into a loop.
fn project_font_files(root: &Path, unused: &mut Vec<(String, String)>) -> Vec<PathBuf> {
    let fonts = root.join("fonts");
    match fs::symlink_metadata(&fonts) {
        Err(error) if error.kind() == io::ErrorKind::NotFound => return Vec::new(),
        Ok(metadata) if metadata.is_symlink() => {
            unused.push(("fonts".to_owned(), LINKED_FOLDER.to_owned()));
            return Vec::new();
        }
        _ => {}
    }
    let mut files = Vec::new();
    let mut directories = vec![fonts];
    while let Some(directory) = directories.pop() {
        let entries = match fs::read_dir(&directory) {
            Ok(entries) => entries,
            Err(error) => {
                unused.push((project_path(root, &directory), error.to_string()));
                continue;
            }
        };
        for entry in entries.filter_map(Result::ok) {
            let path = entry.path();
            let Ok(kind) = entry.file_type() else {
                continue;
            };
            if kind.is_dir() {
                directories.push(path);
            } else if kind.is_symlink() && path.is_dir() {
                unused.push((project_path(root, &path), LINKED_FOLDER.to_owned()));
            } else if path.is_file() && is_supported_font(&path) {
                files.push(path);
            }
        }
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

/// Advances whenever the faces open projects registered for text change.
pub(super) fn project_font_generation() -> u64 {
    GENERATION.load(Ordering::Acquire)
}

/// The faces open projects registered that text uses, and the generation
/// they belong to.
pub(super) fn project_faces() -> (u64, Vec<Typeface>) {
    let registry = lock_registry();
    (GENERATION.load(Ordering::Acquire), registry.active.clone())
}
