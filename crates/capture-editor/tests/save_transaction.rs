//! Filesystem tests use only disposable directories and synthetic RGBA.
//! Subprocess writers are copies of this test executable, never native panels.
use harbor_capture_editor::{
    save_png_new, write_png, Color, Editor, Error, Rect, RgbaImage, SaveStage, Stroke,
};
use std::{
    fs,
    path::PathBuf,
    process::{Command, Stdio},
    sync::atomic::{AtomicUsize, Ordering},
    thread,
    time::{Duration, Instant},
};

static NEXT_DIRECTORY: AtomicUsize = AtomicUsize::new(0);
struct Directory(PathBuf);
impl Directory {
    fn new() -> Self {
        let path = std::env::temp_dir().join(format!(
            "HarborCaptureExport-{}-{}",
            std::process::id(),
            NEXT_DIRECTORY.fetch_add(1, Ordering::Relaxed)
        ));
        fs::create_dir(&path).unwrap();
        Self(path)
    }
    fn entries(&self) -> Vec<PathBuf> {
        fs::read_dir(&self.0)
            .unwrap()
            .map(|entry| entry.unwrap().path())
            .collect()
    }
}
impl Drop for Directory {
    fn drop(&mut self) {
        fs::remove_dir_all(&self.0).unwrap();
    }
}

fn image(value: u8) -> RgbaImage {
    RgbaImage::new(37, 19, vec![value; 37 * 19 * 4]).unwrap()
}
fn encoded(value: u8) -> Vec<u8> {
    let mut bytes = Vec::new();
    write_png(&image(value), &mut bytes).unwrap();
    bytes
}

#[test]
fn saves_unicode_png_without_changing_source_or_editor_history() {
    let root = Directory::new();
    let original = root.0.join("原图 🌿.png");
    fs::write(&original, b"original source preserved").unwrap();
    let output = root.0.join("标注后的副本.png");
    let mut editor = Editor::new(image(255));
    editor.set_crop(Rect::new(1, 1, 30, 15)).unwrap();
    editor
        .add_rectangle(
            Rect::new(2, 2, 20, 10),
            Stroke::new(Color::rgb(255, 0, 0), 2).unwrap(),
        )
        .unwrap();
    let before = editor.render().unwrap();
    editor.save_png_new(&output).unwrap();
    assert_eq!(fs::read(&original).unwrap(), b"original source preserved");
    assert_eq!(editor.render().unwrap(), before);
    assert!(editor.can_undo());
    let mut expected = Vec::new();
    write_png(&before, &mut expected).unwrap();
    assert_eq!(fs::read(&output).unwrap(), expected);
    assert_eq!(root.entries().len(), 2);
    assert!(matches!(
        editor.save_png_new(&original),
        Err(Error::AlreadyExists)
    ));
    assert!(matches!(
        editor.save_png_new(&output),
        Err(Error::AlreadyExists)
    ));
    assert_eq!(fs::read(&original).unwrap(), b"original source preserved");
    assert_eq!(editor.render().unwrap(), before);
}

#[test]
fn existing_file_directory_and_hardlink_are_not_overwritten() {
    let root = Directory::new();
    let original = root.0.join("original.png");
    let alias = root.0.join("alias.png");
    let directory = root.0.join("directory.png");
    fs::write(&original, b"keep source bytes").unwrap();
    fs::hard_link(&original, &alias).unwrap();
    fs::create_dir(&directory).unwrap();
    let before = fs::metadata(&original).unwrap().modified().unwrap();
    for path in [&original, &alias, &directory] {
        assert!(matches!(
            save_png_new(&image(42), path),
            Err(Error::AlreadyExists)
        ));
    }
    assert_eq!(fs::read(&original).unwrap(), b"keep source bytes");
    assert_eq!(fs::read(&alias).unwrap(), b"keep source bytes");
    assert_eq!(fs::metadata(&original).unwrap().modified().unwrap(), before);
    assert_eq!(root.entries().len(), 3);
}

#[test]
fn missing_parent_returns_create_failure_without_partial_destination() {
    let root = Directory::new();
    let output = root.0.join("missing").join("new.png");
    let editor = Editor::new(image(9));
    let before = editor.render().unwrap();
    assert!(matches!(
        editor.save_png_new(&output),
        Err(Error::Io {
            stage: SaveStage::CreateTemporary,
            ..
        })
    ));
    assert!(!output.exists());
    assert!(root.entries().is_empty());
    assert_eq!(editor.render().unwrap(), before);
}

#[test]
fn file_in_parent_position_fails_without_touching_it() {
    let root = Directory::new();
    let parent = root.0.join("not-a-directory");
    fs::write(&parent, b"retain").unwrap();
    assert!(save_png_new(&image(9), &parent.join("new.png")).is_err());
    assert_eq!(fs::read(&parent).unwrap(), b"retain");
    assert_eq!(root.entries(), [parent]);
}

#[cfg(unix)]
#[test]
fn existing_symlink_and_dangling_symlink_are_refused() {
    use std::os::unix::fs::symlink;
    let root = Directory::new();
    let original = root.0.join("original.png");
    fs::write(&original, b"preserve").unwrap();
    for (target, alias) in [
        (original.clone(), root.0.join("alias.png")),
        (root.0.join("missing.png"), root.0.join("dangling.png")),
    ] {
        symlink(target, &alias).unwrap();
        assert!(matches!(
            save_png_new(&image(9), &alias),
            Err(Error::AlreadyExists)
        ));
    }
    assert_eq!(fs::read(&original).unwrap(), b"preserve");
}

fn wait_until(predicate: impl Fn() -> bool) {
    let deadline = Instant::now() + Duration::from_secs(10);
    while !predicate() {
        assert!(Instant::now() < deadline, "test subprocess barrier timeout");
        thread::sleep(Duration::from_millis(10));
    }
}

#[test]
fn subprocess_export_worker() {
    let Some(root) = std::env::var_os("HARBOR_CAPTURE_TEST_DIRECTORY") else {
        return;
    };
    let root = PathBuf::from(root);
    let value: u8 = std::env::var("HARBOR_CAPTURE_TEST_COLOR")
        .unwrap()
        .parse()
        .unwrap();
    fs::write(root.join(format!("{value}.ready")), b"ready").unwrap();
    wait_until(|| root.join("go").exists());
    let result = match save_png_new(&image(value), &root.join("shared.png")) {
        Ok(()) => "saved",
        Err(Error::AlreadyExists) => "exists",
        Err(error) => panic!("unexpected isolated writer failure: {error}"),
    };
    fs::write(root.join(format!("{value}.result")), result).unwrap();
}

#[test]
fn two_processes_racing_same_name_publish_one_complete_image() {
    let root = Directory::new();
    let mut children = Vec::new();
    for value in [31, 207] {
        let mut command = Command::new(std::env::current_exe().unwrap());
        command
            .args(["--exact", "subprocess_export_worker", "--nocapture"])
            .env("HARBOR_CAPTURE_TEST_DIRECTORY", &root.0)
            .env("HARBOR_CAPTURE_TEST_COLOR", value.to_string())
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::piped());
        #[cfg(windows)]
        {
            use std::os::windows::process::CommandExt;
            command.creation_flags(0x0800_0000); // no visible console
        }
        children.push(command.spawn().unwrap());
    }
    wait_until(|| root.0.join("31.ready").exists() && root.0.join("207.ready").exists());
    fs::write(root.0.join("go"), b"go").unwrap();
    for mut child in children {
        let deadline = Instant::now() + Duration::from_secs(10);
        loop {
            if let Some(status) = child.try_wait().unwrap() {
                assert!(status.success());
                break;
            }
            if Instant::now() >= deadline {
                child.kill().unwrap();
                child.wait().unwrap();
                panic!("writer timeout");
            }
            thread::sleep(Duration::from_millis(10));
        }
    }
    let outcomes = [
        fs::read_to_string(root.0.join("31.result")).unwrap(),
        fs::read_to_string(root.0.join("207.result")).unwrap(),
    ];
    assert_eq!(
        outcomes
            .iter()
            .filter(|outcome| *outcome == "saved")
            .count(),
        1
    );
    assert_eq!(
        outcomes
            .iter()
            .filter(|outcome| *outcome == "exists")
            .count(),
        1
    );
    let winner = if outcomes[0] == "saved" { 31 } else { 207 };
    assert_eq!(
        fs::read(root.0.join("shared.png")).unwrap(),
        encoded(winner)
    );
    assert!(root
        .entries()
        .iter()
        .all(|path| path.extension().is_none_or(|extension| extension != "tmp")));
}
