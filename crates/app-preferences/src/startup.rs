use std::path::Path;
#[derive(Clone, Debug, PartialEq, Eq, Default)]
pub struct Entry {
    pub value_type: u32,
    pub bytes: Option<Vec<u8>>,
}
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Observation {
    pub entry: Entry,
    pub disabled_by_windows: bool,
}
impl Observation {
    pub fn registered(&self, command: &Entry) -> bool {
        same_command(&self.entry, command)
    }
    pub fn effective(&self, command: &Entry) -> bool {
        self.registered(command) && !self.disabled_by_windows
    }
}
pub trait StartupBackend {
    fn read(&self) -> Result<Observation, String>;
    /// Implementations re-read and compare before touching their one owned value.
    fn compare_exchange(&mut self, expected: &Entry, next: &Entry) -> Result<(), String>;
    fn description(&self) -> &str;
}
pub fn command(executable: &Path) -> Result<Entry, String> {
    crate::validate_local_path(executable)?;
    let path = executable.to_str().ok_or("executable must be Unicode")?;
    if !path.to_ascii_lowercase().ends_with(".exe") {
        return Err("startup target must be an .exe".into());
    }
    let value = format!("\"{path}\"");
    if value.encode_utf16().count() > 259 {
        return Err("startup command exceeds Windows Run limit".into());
    }
    let bytes = value
        .encode_utf16()
        .chain([0])
        .flat_map(u16::to_le_bytes)
        .collect();
    Ok(Entry {
        value_type: 1,
        bytes: Some(bytes),
    })
}
pub fn same_command(entry: &Entry, expected: &Entry) -> bool {
    fn decode(e: &Entry) -> Option<String> {
        let b = e.bytes.as_ref()?;
        if e.value_type != 1 || b.len() < 4 || b.len() % 2 != 0 {
            return None;
        }
        let mut v = b
            .chunks_exact(2)
            .map(|p| u16::from_le_bytes([p[0], p[1]]))
            .collect::<Vec<_>>();
        if v.pop() != Some(0) || v.contains(&0) {
            return None;
        }
        String::from_utf16(&v)
            .ok()
            .map(|s| s.replace('/', "\\").to_lowercase())
    }
    match (decode(entry), decode(expected)) {
        (Some(a), Some(b)) => a == b,
        _ => false,
    }
}
