use crate::{write_png, Error, RgbaImage, SaveStage};
use std::{
    fs::{self, File, OpenOptions},
    io::{self, BufWriter, Write},
    path::{Path, PathBuf},
    sync::atomic::{AtomicUsize, Ordering},
};

static NEXT_TEMP: AtomicUsize = AtomicUsize::new(0);

/// Save to a new absolute local filename. Any existing destination, including
/// a symbolic link or directory, is refused. No source file is opened.
///
/// The complete PNG is encoded, flushed and synced in a same-directory staging
/// file. Windows publishes with `MoveFileExW(MOVEFILE_WRITE_THROUGH)` without
/// replacement; other platforms use a no-clobber hard link. Ordinary failure
/// removes the staging file. A process killed before publication can leave an
/// unreferenced `.harbor-capture-*.tmp`, never a partial destination image.
///
/// The destination directory must already exist. Success does not change any
/// edit state. Use a `.png` filename for ordinary image viewers.
pub fn save_png_new(image: &RgbaImage, path: &Path) -> Result<(), Error> {
    save_with(image, path, &SystemFiles)
}

trait Output: Write {
    fn sync(&self) -> io::Result<()>;
}

impl Output for File {
    fn sync(&self) -> io::Result<()> {
        self.sync_all()
    }
}

trait Files {
    type File: Output;
    fn create(&self, path: &Path) -> io::Result<Self::File>;
    fn publish(&self, temporary: &Path, destination: &Path) -> io::Result<()>;
}

struct SystemFiles;

impl Files for SystemFiles {
    type File = File;
    fn create(&self, path: &Path) -> io::Result<File> {
        OpenOptions::new().write(true).create_new(true).open(path)
    }
    fn publish(&self, temporary: &Path, destination: &Path) -> io::Result<()> {
        publish_new(temporary, destination)
    }
}

struct Staging(PathBuf);

impl Drop for Staging {
    fn drop(&mut self) {
        // The writer is closed before this guard drops on every return path.
        let _ = fs::remove_file(&self.0);
    }
}

fn save_with<F: Files>(image: &RgbaImage, target: &Path, files: &F) -> Result<(), Error> {
    validate_output_path(target)?;
    match fs::symlink_metadata(target) {
        Ok(_) => return Err(Error::AlreadyExists),
        Err(error) if error.kind() == io::ErrorKind::NotFound => {}
        Err(error) => return Err(Error::io(SaveStage::CheckTarget, error)),
    }
    let parent = target.parent().ok_or(Error::InvalidOutputPath)?;
    let (staging, file) = create_staging(parent, files)?;
    let mut writer = BufWriter::new(file);
    write_png(image, &mut writer).map_err(|error| Error::io(SaveStage::Encode, error))?;
    writer
        .flush()
        .map_err(|error| Error::io(SaveStage::Flush, error))?;
    writer
        .get_ref()
        .sync()
        .map_err(|error| Error::io(SaveStage::Sync, error))?;
    // into_inner also checks the buffered writer before the OS publication.
    let file = writer
        .into_inner()
        .map_err(|error| Error::io(SaveStage::Flush, error.into_error()))?;
    drop(file);
    files
        .publish(&staging.0, target)
        .map_err(|error| Error::io(SaveStage::Publish, error))?;
    Ok(())
}

fn create_staging<F: Files>(directory: &Path, files: &F) -> Result<(Staging, F::File), Error> {
    for _ in 0..64 {
        let sequence = NEXT_TEMP.fetch_add(1, Ordering::Relaxed);
        let path = directory.join(format!(
            ".harbor-capture-{}-{sequence}.tmp",
            std::process::id()
        ));
        match files.create(&path) {
            Ok(file) => return Ok((Staging(path), file)),
            Err(error) if error.kind() == io::ErrorKind::AlreadyExists => continue,
            Err(error) => return Err(Error::io(SaveStage::CreateTemporary, error)),
        }
    }
    Err(Error::io(
        SaveStage::CreateTemporary,
        io::Error::new(
            io::ErrorKind::AlreadyExists,
            "temporary filename attempts exhausted",
        ),
    ))
}

fn validate_output_path(path: &Path) -> Result<(), Error> {
    if !path.is_absolute() || path.file_name().is_none() {
        return Err(Error::InvalidOutputPath);
    }
    let text = path.to_str().ok_or(Error::InvalidOutputPath)?;
    if text.contains('\0') {
        return Err(Error::InvalidOutputPath);
    }
    #[cfg(windows)]
    if !valid_windows_path(text) {
        return Err(Error::InvalidOutputPath);
    }
    #[cfg(not(windows))]
    if text.split('/').any(|part| part == "." || part == "..") || text.ends_with('/') {
        return Err(Error::InvalidOutputPath);
    }
    Ok(())
}

#[cfg(any(windows, test))]
fn valid_windows_path(path: &str) -> bool {
    let bytes = path.as_bytes();
    if bytes.len() < 4
        || !bytes[0].is_ascii_alphabetic()
        || bytes[1] != b':'
        || !matches!(bytes[2], b'\\' | b'/')
        || path.encode_utf16().count() >= 32_700
    {
        return false;
    }
    path[3..].split(['\\', '/']).all(|part| {
        if part.is_empty()
            || part == "."
            || part == ".."
            || part.ends_with(['.', ' '])
            || part.chars().any(|ch| ch < ' ' || "<>:\"|?*".contains(ch))
        {
            return false;
        }
        let stem = part.split('.').next().unwrap_or("").to_ascii_uppercase();
        !matches!(
            stem.as_str(),
            "CON" | "PRN" | "AUX" | "NUL" | "CONIN$" | "CONOUT$"
        ) && !(stem.len() == 4
            && (stem.starts_with("COM") || stem.starts_with("LPT"))
            && matches!(stem.as_bytes()[3], b'1'..=b'9'))
    })
}

#[cfg(windows)]
fn publish_new(temporary: &Path, destination: &Path) -> io::Result<()> {
    use std::os::windows::ffi::OsStrExt;
    #[link(name = "kernel32")]
    extern "system" {
        fn MoveFileExW(existing: *const u16, new: *const u16, flags: u32) -> i32;
    }
    let source: Vec<u16> = temporary.as_os_str().encode_wide().chain([0]).collect();
    let target: Vec<u16> = destination.as_os_str().encode_wide().chain([0]).collect();
    // WRITE_THROUGH only; REPLACE_EXISTING and cross-volume copy are absent.
    if unsafe { MoveFileExW(source.as_ptr(), target.as_ptr(), 0x8) } == 0 {
        Err(io::Error::last_os_error())
    } else {
        Ok(())
    }
}

#[cfg(not(windows))]
fn publish_new(temporary: &Path, destination: &Path) -> io::Result<()> {
    fs::hard_link(temporary, destination)
}

#[cfg(test)]
mod tests;
