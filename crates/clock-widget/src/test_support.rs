use std::{fs, io::ErrorKind, path::PathBuf};
pub(crate) struct Scratch(pub PathBuf);
impl Scratch {
    pub fn new() -> Self {
        let stamp = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_nanos();
        for i in 0..1024 {
            let p = std::env::temp_dir()
                .join(format!("harbor-clock40-{}-{stamp}-{i}", std::process::id()));
            match fs::create_dir(&p) {
                Ok(()) => return Self(p),
                Err(e) if e.kind() == ErrorKind::AlreadyExists => {}
                Err(e) => panic!("{e}"),
            }
        }
        panic!("private fixture paths exhausted")
    }
}
impl Drop for Scratch {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}
