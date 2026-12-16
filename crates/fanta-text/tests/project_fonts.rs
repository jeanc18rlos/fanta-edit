//! Spec 0015 R7: the fonts in a project's `fonts/` folder reach every text
//! engine in the process, engines built before the project opened included,
//! and leave them when the project closes; an engine built from one
//! project's fonts alone takes no other project's (Q3). The registry is
//! process-wide, so this file holds a single test.

use std::{
    collections::BTreeMap,
    fs,
    path::Path,
    sync::{Arc, Barrier},
};

use fanta_text::{
    LayoutEngine, ProjectFonts, TextBuffer, TextStyle, read_project_fonts, register_project_fonts,
};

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

fn refused(file: &str) -> Vec<(String, String)> {
    vec![(
        file.to_owned(),
        format!(
            "another open project registered a different file for {FAMILY} first, \
             and text in {FAMILY} uses that one"
        ),
    )]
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
        write(&base.join("Elsewhere/Elsewhere.ttf"), FIXTURE);
        std::os::unix::fs::symlink(base.join("Elsewhere"), project.join("fonts/shared"))
            .expect("a linked folder");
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
    let brand = register_project_fonts(&project);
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
        brand.report.families,
        BTreeMap::from([(
            FAMILY.to_owned(),
            "fonts/FantaProjectFixture.ttf".to_owned()
        )])
    );
    let unused: BTreeMap<&str, &str> = brand
        .report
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
    expected.extend([
        (
            "fonts/Outside.ttf",
            "it links to a file outside the project",
        ),
        (
            "fonts/shared",
            "it is a link, and linked folders are not followed",
        ),
    ]);
    assert_eq!(unused, expected);
    // Exports read the folder by the same rules, without registering it.
    let (read, left_out) = read_project_fonts(&project);
    assert_eq!(
        read,
        [("fonts/FantaProjectFixture.ttf".to_owned(), FIXTURE.to_vec())]
    );
    assert_eq!(left_out, brand.report.unused);

    let engine = LayoutEngine::new();
    assert_eq!(painted_family(&engine).as_deref(), Some(FAMILY));
    let observer = engine.font_generation_observer();
    let epoch = observer.current();
    assert!(epoch.is_some());

    // A host with projects from different callers open at once reads a
    // project's fonts for an engine of its own instead: it paints with them,
    // registers nothing, and takes no face an open project registered.
    let read = ProjectFonts::read(&project);
    assert_eq!(read.report.families, brand.report.families);
    assert_eq!(read.report.unused, brand.report.unused);
    let private = LayoutEngine::with_project_fonts(&read);
    assert_eq!(painted_family(&private).as_deref(), Some(FAMILY));
    let bare = base.join("Bare");
    fs::create_dir_all(&bare).expect("a project without fonts");
    let bare = LayoutEngine::with_project_fonts(&ProjectFonts::read(&bare));
    assert_ne!(
        painted_family(&bare).as_deref(),
        Some(FAMILY),
        "an engine with its own fonts takes none an open project registered"
    );
    drop((private, read));
    assert_eq!(observer.current(), epoch, "reading fonts registers none");
    assert_eq!(
        register_project_fonts(&project).report.families,
        brand.report.families,
        "opening the project again"
    );
    let copy = base.join("Copy");
    write(&copy.join("fonts/Same.ttf"), FIXTURE);
    let copied = register_project_fonts(&copy);
    assert_eq!(
        copied.report.families,
        BTreeMap::from([(FAMILY.to_owned(), "fonts/Same.ttf".to_owned())]),
        "an identical file in another project is the same face"
    );
    assert!(
        copied.report.unused.is_empty(),
        "{:?}",
        copied.report.unused
    );

    let rival = base.join("Rival");
    let mut different = FIXTURE.to_vec();
    different.extend([0; 4]);
    write(&rival.join("fonts/Rival.ttf"), &different);
    let rivalled = register_project_fonts(&rival);
    assert!(
        rivalled.report.families.is_empty(),
        "{:?}",
        rivalled.report.families
    );
    assert_eq!(rivalled.report.unused, refused("fonts/Rival.ttf"));

    #[cfg(unix)]
    {
        // A cloned repository can make `fonts` itself a link to anywhere.
        let linked = base.join("Linked");
        fs::create_dir_all(&linked).expect("the project folder");
        std::os::unix::fs::symlink(base.join("Elsewhere"), linked.join("fonts"))
            .expect("a linked fonts folder");
        let linked = register_project_fonts(&linked);
        assert!(linked.report.families.is_empty());
        assert_eq!(
            linked.report.unused,
            [(
                "fonts".to_owned(),
                "it is a link, and linked folders are not followed".to_owned()
            )],
            "the folder it links to is not read"
        );
    }
    assert_eq!(
        observer.current(),
        epoch,
        "none of that changed the faces text uses"
    );

    drop(brand);
    assert_eq!(
        observer.current(),
        epoch,
        "the copy, still open, provides the same face"
    );
    assert_eq!(painted_family(&engine).as_deref(), Some(FAMILY));
    drop(copied);
    let rival_epoch = observer.current();
    assert_ne!(
        rival_epoch, epoch,
        "the rival's file takes the family once no project with the first one is open"
    );
    assert_eq!(
        register_project_fonts(&copy).report.unused,
        refused("fonts/Same.ttf"),
        "the family now belongs to the rival"
    );
    assert_eq!(observer.current(), rival_epoch);
    drop(rivalled);
    assert_ne!(observer.current(), rival_epoch);
    assert_ne!(
        painted_family(&engine).as_deref(),
        Some(FAMILY),
        "no open project provides the family"
    );

    fs::remove_dir_all(&base).expect("remove the test projects");
}
