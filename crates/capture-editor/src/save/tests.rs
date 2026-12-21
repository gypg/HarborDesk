//! Fault injection still writes only test-owned local files. Neither real
//! image files nor UI/desktop services are opened.
use super::*;
use std::sync::atomic::{AtomicUsize, Ordering};

static NEXT_DIRECTORY: AtomicUsize = AtomicUsize::new(0);

struct Directory(PathBuf);
impl Directory {
    fn new() -> Self {
        let path = std::env::temp_dir().join(format!(
            "HarborCaptureFault-{}-{}",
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

#[derive(Clone, Copy)]
enum Fault {
    Write,
    Flush,
    Sync,
    Publish,
    TargetAppears,
}

struct FaultFile {
    inner: File,
    fault: Fault,
    written: usize,
}
impl Write for FaultFile {
    fn write(&mut self, data: &[u8]) -> io::Result<usize> {
        if matches!(self.fault, Fault::Write) {
            if self.written >= 9 {
                return Err(io::Error::other("injected full device"));
            }
            let count = self
                .inner
                .write(&data[..data.len().min(9 - self.written)])?;
            self.written += count;
            Ok(count)
        } else {
            self.inner.write(data)
        }
    }
    fn flush(&mut self) -> io::Result<()> {
        if matches!(self.fault, Fault::Flush) {
            Err(io::Error::other("injected flush error"))
        } else {
            self.inner.flush()
        }
    }
}
impl Output for FaultFile {
    fn sync(&self) -> io::Result<()> {
        if matches!(self.fault, Fault::Sync) {
            Err(io::Error::other("injected sync error"))
        } else {
            self.inner.sync_all()
        }
    }
}

struct FaultFiles(Fault);
impl Files for FaultFiles {
    type File = FaultFile;
    fn create(&self, path: &Path) -> io::Result<FaultFile> {
        SystemFiles.create(path).map(|inner| FaultFile {
            inner,
            fault: self.0,
            written: 0,
        })
    }
    fn publish(&self, temporary: &Path, destination: &Path) -> io::Result<()> {
        match self.0 {
            Fault::Publish => Err(io::Error::new(
                io::ErrorKind::PermissionDenied,
                "injected publication denial",
            )),
            Fault::TargetAppears => {
                // A competing save wins after the initial existence check.
                fs::write(destination, b"other writer owns this file")?;
                SystemFiles.publish(temporary, destination)
            }
            _ => SystemFiles.publish(temporary, destination),
        }
    }
}

fn fixture() -> RgbaImage {
    RgbaImage::new(256, 128, vec![91; 256 * 128 * 4]).unwrap()
}

#[test]
fn mid_encode_write_failure_closes_and_removes_partial_staging() {
    let root = Directory::new();
    let result = save_with(
        &fixture(),
        &root.0.join("new.png"),
        &FaultFiles(Fault::Write),
    );
    assert!(matches!(
        result,
        Err(Error::Io {
            stage: SaveStage::Encode,
            ..
        })
    ));
    assert!(root.entries().is_empty());
}

#[test]
fn flush_failure_does_not_publish_and_leaves_no_staging() {
    let root = Directory::new();
    let result = save_with(
        &fixture(),
        &root.0.join("new.png"),
        &FaultFiles(Fault::Flush),
    );
    assert!(matches!(
        result,
        Err(Error::Io {
            stage: SaveStage::Flush,
            ..
        })
    ));
    assert!(root.entries().is_empty());
}

#[test]
fn sync_failure_does_not_publish_and_leaves_no_staging() {
    let root = Directory::new();
    let result = save_with(
        &fixture(),
        &root.0.join("new.png"),
        &FaultFiles(Fault::Sync),
    );
    assert!(matches!(
        result,
        Err(Error::Io {
            stage: SaveStage::Sync,
            ..
        })
    ));
    assert!(root.entries().is_empty());
}

#[test]
fn publish_failure_removes_complete_staging() {
    let root = Directory::new();
    let result = save_with(
        &fixture(),
        &root.0.join("new.png"),
        &FaultFiles(Fault::Publish),
    );
    assert!(matches!(
        result,
        Err(Error::Io {
            stage: SaveStage::Publish,
            ..
        })
    ));
    assert!(root.entries().is_empty());
}

#[test]
fn raced_existing_target_is_never_replaced() {
    let root = Directory::new();
    let path = root.0.join("new.png");
    assert!(matches!(
        save_with(&fixture(), &path, &FaultFiles(Fault::TargetAppears)),
        Err(Error::AlreadyExists)
    ));
    assert_eq!(fs::read(&path).unwrap(), b"other writer owns this file");
    assert_eq!(root.entries(), [path]);
}

#[test]
fn target_lexical_checks_reject_before_any_file_creation() {
    let root = Directory::new();
    for path in [
        PathBuf::from("relative.png"),
        root.0.join("..\\invalid.png"),
        root.0.join("stream.png:alternate"),
        root.0.join("invalid\0.png"),
    ] {
        // Platform-neutral cases plus Windows-specific checks on Windows.
        if cfg!(windows)
            || path == Path::new("relative.png")
            || path.to_string_lossy().contains('\0')
        {
            assert!(matches!(
                save_png_new(&fixture(), &path),
                Err(Error::InvalidOutputPath)
            ));
        }
    }
    assert!(root.entries().is_empty());
}

#[test]
fn windows_path_contract_accepts_unicode_but_rejects_remote_device_parent_and_ads() {
    for path in [r"C:\截图\春日 🌿.png", "D:/Captures/new image.png"] {
        assert!(valid_windows_path(path), "{path}");
    }
    for path in [
        r"relative.png",
        r"C:relative.png",
        r"\server\share\photo.png",
        r"\\server\share\photo.png",
        r"\\?\C:\photo.png",
        r"\\.\C:\photo.png",
        r"C:\captures\..\photo.png",
        r"C:\captures\.\photo.png",
        r"C:\captures\photo.png:ads",
        r"C:\captures\",
        r"C:\captures\\photo.png",
        r"C:\captures\NUL.png",
        r"C:\captures\COM1.png",
        r"C:\captures\LPT9.png",
        r"C:\captures\bad?.png",
        "C:\\captures\\trailing .",
        "C:\\captures\\bad\0.png",
    ] {
        assert!(!valid_windows_path(path), "{path:?}");
    }
}
