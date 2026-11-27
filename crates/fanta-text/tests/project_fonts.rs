//! Spec 0015 R7: the fonts in a project's `fonts/` folder reach every text
//! engine in the process, engines built before the project opened included.
//! The registry is process-wide, so this file holds a single test.

use std::{
    collections::BTreeMap,
    fs,
    path::Path,
    sync::{Arc, Barrier},
};

use fanta_text::{LayoutEngine, TextBuffer, TextStyle, register_project_fonts};

const FAMILY: &str = "Fanta Project Fixture";
/// An original font of box glyphs for printable ASCII, built with fontTools'
/// `FontBuilder` under a family name no machine has.
const FIXTURE: &[u8] = include_bytes!("fixtures/FantaProjectFixture.ttf");

/// The family of the face that paints "Hi" set in [`FAMILY`].
fn painted_family(engine: &LayoutEngine) -> Option<String> {
    let style = TextStyle {
        font_family: FAMILY.to_owned(),
        ..TextStyle::default()
    };
    engine
        .layout(&TextBuffer::from_str("Hi", style), 1000.0)
        .shaped_glyph_runs()
        .first()
        .map(|run| run.font().typeface().family_name())
}

fn write(path: &Path, bytes: &[u8]) {
    fs::create_dir_all(path.parent().expect("a parent folder")).expect("create the folder");
    fs::write(path, bytes).expect("write the file");
}

#[test]
fn project_fonts_reach_engines_built_before_the_project_opened() {
    let base = Path::new(env!("CARGO_TARGET_TMPDIR"))
        .join(format!("project-fonts-{}", std::process::id()));
    match fs::remove_dir_all(&base) {
        Ok(()) => {}
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => {}
        Err(error) => panic!("clearing {}: {error}", base.display()),
    }
    let project = base.join("Brand");
    write(&project.join("fonts/FantaProjectFixture.ttf"), FIXTURE);
    write(&project.join("fonts/notes/Broken.otf"), b"not a font");
    fs::File::create(project.join("fonts/Huge.ttf"))
        .and_then(|file| file.set_len(33 * 1024 * 1024))
        .expect("a sparse file over the size limit");
    #[cfg(unix)]
    {
        write(&base.join("Outside.ttf"), FIXTURE);
        std::os::unix::fs::symlink(base.join("Outside.ttf"), project.join("fonts/Outside.ttf"))
            .expect("a link out of the project");
    }

    // Each thread lays text out with its own engine; this one is built and
    // has shaped the family before the project opens.
    let barrier = Arc::new(Barrier::new(2));
    let other_thread = std::thread::spawn({
        let barrier = barrier.clone();
        move || {
            let engine = LayoutEngine::new();
            let before = painted_family(&engine);
            let observer = engine.font_generation_observer();
            let epoch_before = observer.current();
            barrier.wait();
            barrier.wait();
            let epoch_after = observer.current();
            (before, epoch_before, epoch_after, painted_family(&engine))
        }
    });
    barrier.wait();
    let report = register_project_fonts(&project);
    barrier.wait();
    let (before, epoch_before, epoch_after, after) =
        other_thread.join().expect("the other thread's layouts");

    assert_ne!(
        before.as_deref(),
        Some(FAMILY),
        "the machine has no such family"
    );
    assert_ne!(
        epoch_before, epoch_after,
        "an engine's font epoch changes as soon as a project registers faces"
    );
    assert_eq!(after.as_deref(), Some(FAMILY));
    assert_eq!(
        report.families,
        BTreeMap::from([(
            FAMILY.to_owned(),
            "fonts/FantaProjectFixture.ttf".to_owned()
        )])
    );
    let unused: BTreeMap<&str, &str> = report
        .unused
        .iter()
        .map(|(file, reason)| (file.as_str(), reason.as_str()))
        .collect();
    let mut expected = BTreeMap::from([
        ("fonts/Huge.ttf", "it is larger than 32 MiB"),
        (
            "fonts/notes/Broken.otf",
            "it is not a font file Fanta can read",
        ),
    ]);
    #[cfg(unix)]
    expected.insert(
        "fonts/Outside.ttf",
        "it links to a file outside the project",
    );
    assert_eq!(unused, expected);

    let engine = LayoutEngine::new();
    assert_eq!(painted_family(&engine).as_deref(), Some(FAMILY));
    let observer = engine.font_generation_observer();
    let epoch = observer.current();
    assert!(epoch.is_some());
    assert_eq!(
        register_project_fonts(&project).families,
        report.families,
        "opening the project again"
    );
    let copy = base.join("Copy");
    write(&copy.join("fonts/Same.ttf"), FIXTURE);
    let copied = register_project_fonts(&copy);
    assert_eq!(
        copied.families,
        BTreeMap::from([(FAMILY.to_owned(), "fonts/Same.ttf".to_owned())]),
        "an identical file in another project is the same face"
    );
    assert!(copied.unused.is_empty(), "{:?}", copied.unused);

    let rival = base.join("Rival");
    let mut different = FIXTURE.to_vec();
    different.extend([0; 4]);
    write(&rival.join("fonts/Rival.ttf"), &different);
    let rivalled = register_project_fonts(&rival);
    assert!(rivalled.families.is_empty(), "{:?}", rivalled.families);
    assert_eq!(
        rivalled.unused,
        [(
            "fonts/Rival.ttf".to_owned(),
            format!(
                "another project registered a different file for {FAMILY} first, \
                 and text in {FAMILY} uses that one"
            ),
        )]
    );
    assert_eq!(observer.current(), epoch, "none of that registered a face");

    fs::remove_dir_all(&base).expect("remove the test projects");
}
