use crate::{resolve_data_root_from_env, store, validate_local_path};
use serde::{
    de::{self, MapAccess, Visitor},
    Deserialize, Deserializer, Serialize,
};
use serde_json::value::{to_raw_value, RawValue};
use sha2::{Digest, Sha256};
use std::{
    collections::{BTreeMap, BTreeSet},
    fmt,
    fs::{self, File, OpenOptions},
    io::Read,
    path::{Path, PathBuf},
};

const FILE_NAME: &str = "smooth-layout.json";
const BACKUP_NAME: &str = "smooth-layout.json.bak";
const VERSION: u32 = 1;
const MAX_DEPTH: usize = 48;

#[derive(Clone, Copy, Debug, Eq, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Section {
    Tools,
    Apps,
    Status,
}

pub type Order = [Section; 3];
pub const DEFAULT_ORDER: Order = [Section::Tools, Section::Apps, Section::Status];

#[derive(Clone, Copy, Debug, Eq, PartialEq, Serialize, Deserialize)]
pub enum Module {
    #[serde(rename = "builtin.launcher")]
    Launcher,
    #[serde(rename = "builtin.search")]
    Search,
    #[serde(rename = "builtin.overview")]
    Overview,
    #[serde(rename = "builtin.apps")]
    Apps,
    #[serde(rename = "builtin.tray")]
    Tray,
    #[serde(rename = "builtin.activity")]
    Activity,
    #[serde(rename = "builtin.controls")]
    Controls,
}

pub const BUILTIN_MODULES: [Module; 7] = [
    Module::Launcher,
    Module::Search,
    Module::Overview,
    Module::Apps,
    Module::Tray,
    Module::Activity,
    Module::Controls,
];

#[derive(Clone, Debug, Eq, PartialEq, Serialize)]
pub struct Snapshot {
    pub order: Order,
    pub hidden: Vec<Module>,
    pub revision: String,
    pub writable: bool,
    pub recovered: bool,
}

#[derive(Clone, Eq, PartialEq, Serialize)]
struct FileImage {
    text: String,
    read_only: bool,
}

type FileInput = Result<Option<FileImage>, String>;

#[derive(Eq, PartialEq, Serialize)]
struct Inputs {
    primary: FileInput,
    backup: FileInput,
}

#[derive(Default, Serialize)]
#[serde(transparent)]
struct Fields(BTreeMap<String, Box<RawValue>>);

enum Decoded {
    Missing,
    Current {
        fields: Fields,
        order: Order,
        hidden: Vec<Module>,
    },
    Unsupported,
    Invalid,
}

struct State {
    inputs: Inputs,
    fields: Option<Fields>,
    snapshot: Snapshot,
}

pub fn load_from_env() -> Snapshot {
    layout_directory()
        .and_then(|directory| inspect(&directory))
        .map(|state| state.snapshot)
        .unwrap_or_else(|_| unavailable())
}

pub fn save_from_env(
    expected_revision: &str,
    order: Order,
    hidden: Vec<Module>,
) -> Result<Snapshot, String> {
    save_in(&layout_directory()?, expected_revision, order, hidden)
}

fn layout_directory() -> Result<PathBuf, String> {
    resolve_data_root_from_env()
        .map(|root| root.join("Layout"))
        .ok_or_else(|| "Smooth layout data directory is unavailable".into())
}

fn unavailable() -> Snapshot {
    Snapshot {
        order: DEFAULT_ORDER,
        hidden: Vec::new(),
        revision: String::new(),
        writable: false,
        recovered: false,
    }
}

fn validate_order(order: Order) -> Result<(), String> {
    if DEFAULT_ORDER.iter().all(|section| order.contains(section)) {
        Ok(())
    } else {
        Err("Smooth order must contain tools, apps and status exactly once".into())
    }
}

fn validate_hidden(hidden: &[Module]) -> Result<(), String> {
    for (index, module) in hidden.iter().enumerate() {
        if hidden[..index].contains(module) {
            return Err("Smooth hidden modules must be unique".into());
        }
    }
    Ok(())
}

fn hidden_entries(fields: &Fields) -> Result<Vec<Box<RawValue>>, String> {
    let Some(hidden) = fields.0.get("hidden") else {
        return Ok(Vec::new());
    };
    let entries: Vec<Box<RawValue>> =
        serde_json::from_str(hidden.get()).map_err(|error| error.to_string())?;
    let mut identifiers = BTreeSet::new();
    for entry in &entries {
        let identifier: String =
            serde_json::from_str(entry.get()).map_err(|error| error.to_string())?;
        if identifier.is_empty()
            || identifier
                .chars()
                .any(|character| character.is_whitespace() || character.is_control())
        {
            return Err(
                "Smooth hidden module IDs must be nonempty without whitespace or control characters"
                    .into(),
            );
        }
        if !identifiers.insert(identifier) {
            return Err("Smooth hidden module IDs must be unique".into());
        }
    }
    Ok(entries)
}

fn read_file(path: &Path) -> FileInput {
    let metadata = match fs::symlink_metadata(path) {
        Ok(metadata) => metadata,
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => return Ok(None),
        Err(error) => return Err(error.to_string()),
    };
    if !metadata.is_file() || store::reparse(&metadata) || metadata.len() > store::MAX_BYTES as u64
    {
        return Err("Smooth layout must be a regular file within 64 KiB".into());
    }
    let mut options = OpenOptions::new();
    options.read(true);
    #[cfg(windows)]
    {
        use std::os::windows::fs::OpenOptionsExt;
        options.custom_flags(0x00200000);
    }
    let file = options.open(path).map_err(|error| error.to_string())?;
    let metadata = file.metadata().map_err(|error| error.to_string())?;
    if !metadata.is_file() || store::reparse(&metadata) || metadata.len() > store::MAX_BYTES as u64
    {
        return Err("unsafe Smooth layout file".into());
    }
    let mut bytes = Vec::new();
    file.take(store::MAX_BYTES as u64 + 1)
        .read_to_end(&mut bytes)
        .map_err(|error| error.to_string())?;
    if bytes.len() > store::MAX_BYTES {
        return Err("Smooth layout exceeds 64 KiB".into());
    }
    Ok(Some(FileImage {
        text: String::from_utf8(bytes).map_err(|error| error.to_string())?,
        read_only: metadata.permissions().readonly(),
    }))
}

fn read_inputs(directory: &Path) -> Result<Inputs, String> {
    validate_local_path(directory)?;
    store::safe_ancestors(directory)?;
    Ok(Inputs {
        primary: read_file(&directory.join(FILE_NAME)),
        backup: read_file(&directory.join(BACKUP_NAME)),
    })
}

fn file_writable(input: &FileInput) -> bool {
    match input {
        Ok(Some(image)) => !image.read_only,
        Ok(None) => true,
        Err(_) => false,
    }
}

fn inspect(directory: &Path) -> Result<State, String> {
    let inputs = read_inputs(directory)?;
    if read_inputs(directory)? != inputs {
        return Err("Smooth layout changed during read; refresh required".into());
    }
    let primary = decode_input(&inputs.primary);
    let backup = decode_input(&inputs.backup);
    let identity = serde_json::to_vec(&(directory, &inputs)).map_err(|error| error.to_string())?;
    let mut snapshot = Snapshot {
        revision: format!("{:x}", Sha256::digest(identity)),
        ..unavailable()
    };
    let fields = match primary {
        Decoded::Current {
            fields,
            order,
            hidden,
        } => {
            snapshot.order = order;
            snapshot.hidden = hidden;
            snapshot.writable = file_writable(&inputs.primary)
                && file_writable(&inputs.backup)
                && matches!(&backup, Decoded::Missing | Decoded::Current { .. });
            Some(fields)
        }
        Decoded::Unsupported => None,
        Decoded::Missing if matches!(&backup, Decoded::Missing) => {
            snapshot.writable = true;
            None
        }
        Decoded::Missing | Decoded::Invalid => {
            if let Decoded::Current { order, hidden, .. } = backup {
                snapshot.order = order;
                snapshot.hidden = hidden;
                snapshot.recovered = true;
            }
            None
        }
    };
    Ok(State {
        inputs,
        fields,
        snapshot,
    })
}

fn check_expected(state: &State, expected_revision: &str) -> Result<(), String> {
    if state.snapshot.revision != expected_revision {
        return Err("Smooth layout changed externally; refresh required".into());
    }
    if !state.snapshot.writable {
        return Err(
            "Smooth layout is damaged, unsupported or read-only; original files retained".into(),
        );
    }
    Ok(())
}

fn save_in(
    directory: &Path,
    expected_revision: &str,
    order: Order,
    hidden: Vec<Module>,
) -> Result<Snapshot, String> {
    validate_order(order)?;
    validate_hidden(&hidden)?;
    let before = inspect(directory)?;
    check_expected(&before, expected_revision)?;
    if before.snapshot.order == order && before.snapshot.hidden == hidden {
        return Ok(before.snapshot);
    }
    store::safe_ancestors(directory)?;
    fs::create_dir_all(directory).map_err(|error| error.to_string())?;
    store::safe_ancestors(directory)?;
    let _lock = SaveLock::acquire(directory)?;
    let mut current = inspect(directory)?;
    check_expected(&current, expected_revision)?;
    let mut fields = current.fields.take().unwrap_or_default();
    let mut entries = hidden_entries(&fields)?;
    entries.retain(|entry| serde_json::from_str::<Module>(entry.get()).is_err());
    for module in hidden {
        entries.push(to_raw_value(&module).map_err(|error| error.to_string())?);
    }
    for (name, value) in [
        ("version", to_raw_value(&VERSION)),
        ("order", to_raw_value(&order)),
        ("hidden", to_raw_value(&entries)),
        ("revision", to_raw_value(&store::nonce())),
    ] {
        fields
            .0
            .insert(name.into(), value.map_err(|error| error.to_string())?);
    }
    let mut text = serde_json::to_string_pretty(&fields).map_err(|error| error.to_string())?;
    text.push('\n');
    if text.len() > store::MAX_BYTES {
        return Err("Smooth layout exceeds 64 KiB; original files retained".into());
    }
    if read_inputs(directory)? != current.inputs {
        return Err("Smooth layout changed before save; refresh required".into());
    }
    let mut expected = current.inputs;
    if let Ok(Some(primary)) = &expected.primary {
        store::write_atomic(&directory.join(BACKUP_NAME), primary.text.as_bytes())?;
        expected.backup = expected.primary.clone();
    }
    if read_inputs(directory)? != expected {
        return Err("Smooth layout changed before commit; original main retained".into());
    }
    store::write_atomic(&directory.join(FILE_NAME), text.as_bytes())?;
    let saved = inspect(directory)?;
    if !matches!(&saved.inputs.primary, Ok(Some(image)) if image.text == text) {
        return Err("Smooth layout changed after commit; refresh required".into());
    }
    Ok(saved.snapshot)
}

fn decode_input(input: &FileInput) -> Decoded {
    match input {
        Ok(None) => Decoded::Missing,
        Ok(Some(image)) => decode(&image.text).unwrap_or(Decoded::Invalid),
        Err(_) => Decoded::Invalid,
    }
}

pub fn validate_backup(text: &str) -> Result<(), String> {
    if text.len() > store::MAX_BYTES || !matches!(decode(text)?, Decoded::Current { .. }) {
        return Err("Unsupported Smooth layout backup".into());
    }
    Ok(())
}

fn decode(text: &str) -> Result<Decoded, String> {
    let fields: Fields = serde_json::from_str(text.strip_prefix('\u{feff}').unwrap_or(text))
        .map_err(|error| error.to_string())?;
    let version = fields.0.get("version").ok_or("missing Smooth version")?;
    if version.get() != "1" {
        return Ok(Decoded::Unsupported);
    }
    for value in fields.0.values() {
        validate_value(value, 1)?;
    }
    let order: Order =
        serde_json::from_str(fields.0.get("order").ok_or("missing Smooth order")?.get())
            .map_err(|error| error.to_string())?;
    validate_order(order)?;
    let hidden = hidden_entries(&fields)?
        .iter()
        .filter_map(|entry| serde_json::from_str::<Module>(entry.get()).ok())
        .collect();
    if let Some(revision) = fields.0.get("revision") {
        serde_json::from_str::<String>(revision.get()).map_err(|error| error.to_string())?;
    }
    Ok(Decoded::Current {
        fields,
        order,
        hidden,
    })
}

fn validate_value(value: &RawValue, depth: usize) -> Result<(), String> {
    if depth > MAX_DEPTH {
        return Err("Smooth layout nesting exceeds 48 levels".into());
    }
    match value.get().as_bytes().first() {
        Some(b'{') => {
            let fields: Fields =
                serde_json::from_str(value.get()).map_err(|error| error.to_string())?;
            for nested in fields.0.values() {
                validate_value(nested, depth + 1)?;
            }
        }
        Some(b'[') => {
            let elements: Vec<Box<RawValue>> =
                serde_json::from_str(value.get()).map_err(|error| error.to_string())?;
            for nested in elements {
                validate_value(&nested, depth + 1)?;
            }
        }
        _ => {}
    }
    Ok(())
}

impl<'de> Deserialize<'de> for Fields {
    fn deserialize<DeserializerType>(
        deserializer: DeserializerType,
    ) -> Result<Self, DeserializerType::Error>
    where
        DeserializerType: Deserializer<'de>,
    {
        struct FieldsVisitor;

        impl<'de> Visitor<'de> for FieldsVisitor {
            type Value = Fields;

            fn expecting(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
                formatter.write_str("a JSON object with unique member names")
            }

            fn visit_map<Access>(self, mut access: Access) -> Result<Fields, Access::Error>
            where
                Access: MapAccess<'de>,
            {
                let mut fields = BTreeMap::new();
                while let Some(name) = access.next_key::<String>()? {
                    if fields.contains_key(&name) {
                        return Err(de::Error::custom(format!("duplicate Smooth field: {name}")));
                    }
                    fields.insert(name, access.next_value::<Box<RawValue>>()?);
                }
                Ok(Fields(fields))
            }
        }

        deserializer.deserialize_map(FieldsVisitor)
    }
}

struct SaveLock {
    _file: File,
}

impl SaveLock {
    fn acquire(directory: &Path) -> Result<Self, String> {
        let path = directory.join(".smooth-layout-save.lock");
        match fs::symlink_metadata(&path) {
            Ok(metadata) if !metadata.is_file() || store::reparse(&metadata) => {
                return Err("unsafe Smooth layout lock".into());
            }
            Err(error) if error.kind() != std::io::ErrorKind::NotFound => {
                return Err(error.to_string());
            }
            _ => {}
        }
        let mut options = OpenOptions::new();
        options.read(true).write(true).create(true).truncate(false);
        #[cfg(windows)]
        {
            use std::os::windows::fs::OpenOptionsExt;
            options.share_mode(0).custom_flags(0x00200000);
        }
        let file = options
            .open(&path)
            .map_err(|error| format!("Smooth layout lock: {error}"))?;
        let metadata = file.metadata().map_err(|error| error.to_string())?;
        if !metadata.is_file() || store::reparse(&metadata) {
            return Err("unsafe Smooth layout lock".into());
        }
        file.try_lock()
            .map_err(|error| format!("Smooth layout is being saved; retry required: {error}"))?;
        Ok(Self { _file: file })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const ORIGINAL: &str = r#"{"version":1,"order":["tools","apps","status"]}"#;
    const MOVED: Order = [Section::Status, Section::Tools, Section::Apps];

    struct Workspace {
        directory: PathBuf,
    }

    impl Workspace {
        fn new() -> Self {
            Self {
                directory: std::env::temp_dir().join(format!("harbor-smooth-{}", store::nonce())),
            }
        }

        fn write(&self, name: &str, bytes: impl AsRef<[u8]>) {
            fs::create_dir_all(&self.directory).unwrap();
            fs::write(self.directory.join(name), bytes).unwrap();
        }

        fn snapshot(&self) -> Snapshot {
            inspect(&self.directory).unwrap().snapshot
        }
    }

    impl Drop for Workspace {
        fn drop(&mut self) {
            let _ = fs::remove_dir_all(&self.directory);
        }
    }

    #[test]
    fn accepts_exactly_the_six_permutations() {
        let mut accepted = 0;
        for first in DEFAULT_ORDER {
            for second in DEFAULT_ORDER {
                for third in DEFAULT_ORDER {
                    let order = [first, second, third];
                    let expected = first != second && first != third && second != third;
                    assert_eq!(validate_order(order).is_ok(), expected);
                    accepted += usize::from(expected);
                }
            }
        }
        assert_eq!(accepted, 6);
        assert_eq!(
            serde_json::to_string(&DEFAULT_ORDER).unwrap(),
            r#"["tools","apps","status"]"#
        );
        for order in [
            r#"[]"#,
            r#"["tools","apps"]"#,
            r#"["tools","apps","status","tools"]"#,
            r#"["tools","apps","unknown"]"#,
            r#"["tools","tools","status"]"#,
        ] {
            let text = format!(r#"{{"version":1,"order":{order}}}"#);
            assert!(decode(&text).is_err());
        }
    }

    #[test]
    fn missing_load_and_default_save_leave_directory_absent() {
        let workspace = Workspace::new();
        let snapshot = workspace.snapshot();
        assert_eq!(snapshot.order, DEFAULT_ORDER);
        assert!(snapshot.hidden.is_empty());
        assert!(snapshot.writable);
        assert!(!snapshot.recovered);
        let saved = save_in(
            &workspace.directory,
            &snapshot.revision,
            DEFAULT_ORDER,
            Vec::new(),
        )
        .unwrap();
        assert_eq!(saved, snapshot);
        assert!(!workspace.directory.exists());
        assert!(save_in(
            &workspace.directory,
            &snapshot.revision,
            [Section::Tools; 3],
            Vec::new(),
        )
        .is_err());
        assert!(!workspace.directory.exists());
    }

    #[test]
    fn save_round_trip_backup_noop_and_stale_revision() {
        let workspace = Workspace::new();
        let initial = workspace.snapshot();
        let first = save_in(&workspace.directory, &initial.revision, MOVED, Vec::new()).unwrap();
        assert_eq!(first, workspace.snapshot());
        assert!(!workspace.directory.join(BACKUP_NAME).exists());
        let first_bytes = fs::read(workspace.directory.join(FILE_NAME)).unwrap();
        let second = save_in(
            &workspace.directory,
            &first.revision,
            DEFAULT_ORDER,
            Vec::new(),
        )
        .unwrap();
        assert_eq!(
            fs::read(workspace.directory.join(BACKUP_NAME)).unwrap(),
            first_bytes
        );
        let unchanged = read_inputs(&workspace.directory).unwrap();
        assert!(save_in(&workspace.directory, &first.revision, MOVED, Vec::new()).is_err());
        assert!(read_inputs(&workspace.directory).unwrap() == unchanged);
        assert_eq!(
            save_in(
                &workspace.directory,
                &second.revision,
                DEFAULT_ORDER,
                Vec::new(),
            )
            .unwrap(),
            second
        );
        assert!(read_inputs(&workspace.directory).unwrap() == unchanged);
        let third = save_in(&workspace.directory, &second.revision, MOVED, Vec::new()).unwrap();
        assert_ne!(first.revision, third.revision);
        assert!(save_in(
            &workspace.directory,
            &first.revision,
            DEFAULT_ORDER,
            Vec::new(),
        )
        .is_err());
    }

    #[test]
    fn revisions_bind_path_primary_and_backup_bytes() {
        let workspace = Workspace::new();
        let other = Workspace::new();
        let initial = workspace.snapshot();
        assert!(save_in(&other.directory, &initial.revision, MOVED, Vec::new()).is_err());
        assert!(!other.directory.exists());
        workspace.write(FILE_NAME, ORIGINAL);
        let before = workspace.snapshot();
        workspace.write(FILE_NAME, format!("{ORIGINAL}\n"));
        assert!(save_in(&workspace.directory, &before.revision, MOVED, Vec::new()).is_err());
        let before = workspace.snapshot();
        workspace.write(BACKUP_NAME, ORIGINAL);
        assert!(save_in(&workspace.directory, &before.revision, MOVED, Vec::new()).is_err());
        assert_eq!(
            fs::read(workspace.directory.join(FILE_NAME)).unwrap(),
            format!("{ORIGINAL}\n").as_bytes()
        );
    }

    #[test]
    fn unknown_values_and_large_numbers_survive_with_original_backup() {
        let workspace = Workspace::new();
        let extension = r#"{ "big":184467440737095516160123456789, "exponent":1e99999, "tiny":-0.000000000000000000000123456789, "text":"\u6d77\u6e2f" }"#;
        let modules = r#"[{"id":"future.clock","options":{"number":9007199254740993123456789}}]"#;
        let original = format!("\u{feff}{{\"version\":1,\"order\":[\"tools\",\"apps\",\"status\"],\"extension\":{extension},\"modules\":{modules}}}");
        workspace.write(FILE_NAME, &original);
        let before = workspace.snapshot();
        let saved = save_in(&workspace.directory, &before.revision, MOVED, Vec::new()).unwrap();
        assert_eq!(saved.order, MOVED);
        let fields = inspect(&workspace.directory).unwrap().fields.unwrap();
        assert_eq!(fields.0["extension"].get(), extension);
        assert_eq!(fields.0["modules"].get(), modules);
        assert_eq!(
            fs::read(workspace.directory.join(BACKUP_NAME)).unwrap(),
            original.as_bytes()
        );
    }

    #[test]
    fn corrupt_or_missing_primary_recovers_without_writing() {
        let workspace = Workspace::new();
        workspace.write(BACKUP_NAME, ORIGINAL);
        for primary in [
            None,
            Some(b"{".as_slice()),
            Some(b"\xff".as_slice()),
            Some(br#"{"version":1,"order":["tools","tools","status"]}"#.as_slice()),
        ] {
            if let Some(bytes) = primary {
                workspace.write(FILE_NAME, bytes);
            }
            let before = read_inputs(&workspace.directory).unwrap();
            let recovered = workspace.snapshot();
            assert_eq!(recovered.order, DEFAULT_ORDER);
            assert!(recovered.hidden.is_empty());
            assert!(recovered.recovered);
            assert!(!recovered.writable);
            assert!(save_in(&workspace.directory, &recovered.revision, MOVED, Vec::new()).is_err());
            assert!(read_inputs(&workspace.directory).unwrap() == before);
        }
    }

    #[test]
    fn unsupported_primary_never_uses_old_backup() {
        let workspace = Workspace::new();
        workspace.write(
            BACKUP_NAME,
            r#"{"version":1,"order":["status","tools","apps"],"hidden":["builtin.activity"]}"#,
        );
        for version in ["2", "4294967296", "184467440737095516160123456789"] {
            workspace.write(
                FILE_NAME,
                format!(r#"{{"version":{version},"order":["status","tools","apps"]}}"#),
            );
            let before = read_inputs(&workspace.directory).unwrap();
            let snapshot = workspace.snapshot();
            assert_eq!(snapshot.order, DEFAULT_ORDER);
            assert!(snapshot.hidden.is_empty());
            assert!(!snapshot.recovered);
            assert!(!snapshot.writable);
            assert!(save_in(&workspace.directory, &snapshot.revision, MOVED, Vec::new()).is_err());
            assert!(read_inputs(&workspace.directory).unwrap() == before);
        }
    }

    #[test]
    fn invalid_primary_and_protected_backups_are_preserved() {
        let workspace = Workspace::new();
        workspace.write(FILE_NAME, b"{");
        let snapshot = workspace.snapshot();
        assert!(!snapshot.writable);
        assert!(!snapshot.recovered);
        assert!(save_in(&workspace.directory, &snapshot.revision, MOVED, Vec::new()).is_err());
        assert_eq!(fs::read(workspace.directory.join(FILE_NAME)).unwrap(), b"{");
        workspace.write(FILE_NAME, ORIGINAL);
        for backup in ["{", r#"{"version":2,"order":[]}"#] {
            workspace.write(BACKUP_NAME, backup);
            let before = read_inputs(&workspace.directory).unwrap();
            let snapshot = workspace.snapshot();
            assert_eq!(snapshot.order, DEFAULT_ORDER);
            assert!(!snapshot.writable);
            assert!(save_in(&workspace.directory, &snapshot.revision, MOVED, Vec::new()).is_err());
            assert!(read_inputs(&workspace.directory).unwrap() == before);
        }
    }

    #[test]
    fn duplicate_keys_and_excessive_depth_are_rejected() {
        for text in [
            r#"{"version":1,"order":["tools","apps","status"],"ord\u0065r":["status","tools","apps"]}"#,
            r#"{"version":1,"order":["tools","apps","status"],"unknown":[{"key":1,"k\u0065y":2}]}"#,
            r#"{"version":1,"order":["tools","apps","status"],"hidden":[],"hidd\u0065n":["builtin.apps"]}"#,
        ] {
            assert!(decode(text).is_err());
        }
        let nested = format!(
            "{}0{}",
            "[".repeat(MAX_DEPTH + 1),
            "]".repeat(MAX_DEPTH + 1)
        );
        let text =
            format!(r#"{{"version":1,"order":["tools","apps","status"],"unknown":{nested}}}"#);
        assert!(decode(&text).is_err());
    }

    #[test]
    fn oversized_and_read_only_files_are_not_replaced() {
        let workspace = Workspace::new();
        workspace.write(FILE_NAME, vec![b' '; store::MAX_BYTES + 1]);
        let snapshot = workspace.snapshot();
        assert!(!snapshot.writable);
        assert!(save_in(&workspace.directory, &snapshot.revision, MOVED, Vec::new()).is_err());
        assert_eq!(
            fs::metadata(workspace.directory.join(FILE_NAME))
                .unwrap()
                .len(),
            store::MAX_BYTES as u64 + 1
        );
        workspace.write(FILE_NAME, ORIGINAL);
        let path = workspace.directory.join(FILE_NAME);
        let original_permissions = fs::metadata(&path).unwrap().permissions();
        let mut permissions = original_permissions.clone();
        permissions.set_readonly(true);
        fs::set_permissions(&path, permissions).unwrap();
        let snapshot = workspace.snapshot();
        let result = save_in(&workspace.directory, &snapshot.revision, MOVED, Vec::new());
        fs::set_permissions(&path, original_permissions).unwrap();
        assert_eq!(snapshot.order, DEFAULT_ORDER);
        assert!(!snapshot.writable);
        assert!(result.is_err());
        assert_eq!(fs::read(path).unwrap(), ORIGINAL.as_bytes());
        assert!(!workspace.directory.join(BACKUP_NAME).exists());
    }

    #[test]
    fn competing_saves_commit_only_one_snapshot() {
        use std::sync::{Arc, Barrier};

        let workspace = Workspace::new();
        workspace.write(FILE_NAME, ORIGINAL);
        let revision = workspace.snapshot().revision;
        let barrier = Arc::new(Barrier::new(3));
        let mut workers = Vec::new();
        for order in [MOVED, [Section::Apps, Section::Status, Section::Tools]] {
            let directory = workspace.directory.clone();
            let expected = revision.clone();
            let ready = barrier.clone();
            workers.push(std::thread::spawn(move || {
                ready.wait();
                save_in(&directory, &expected, order, Vec::new())
            }));
        }
        barrier.wait();
        let results: Vec<_> = workers
            .into_iter()
            .map(|worker| worker.join().unwrap())
            .collect();
        assert_eq!(results.iter().filter(|result| result.is_ok()).count(), 1);
        assert_eq!(
            fs::read(workspace.directory.join(BACKUP_NAME)).unwrap(),
            ORIGINAL.as_bytes()
        );
        let saved = workspace.snapshot();
        assert!(results
            .into_iter()
            .any(|result| result == Ok(saved.clone())));
    }

    #[test]
    fn modules_use_stable_ids_in_snapshots() {
        let modules = BUILTIN_MODULES;
        let identifiers = [
            "builtin.launcher",
            "builtin.search",
            "builtin.overview",
            "builtin.apps",
            "builtin.tray",
            "builtin.activity",
            "builtin.controls",
        ];
        for (module, identifier) in modules.into_iter().zip(identifiers) {
            let copied = module;
            let encoded = serde_json::to_string(&module).unwrap();
            assert_eq!(encoded, format!("\"{identifier}\""));
            assert_eq!(serde_json::from_str::<Module>(&encoded).unwrap(), copied);
        }
        let snapshot = Snapshot {
            hidden: modules.to_vec(),
            ..unavailable()
        };
        assert_eq!(
            serde_json::to_value(&snapshot).unwrap()["hidden"],
            serde_json::to_value(identifiers).unwrap()
        );
        for invalid in [r#""launcher""#, r#""builtin.future""#, "null", "1"] {
            assert!(serde_json::from_str::<Module>(invalid).is_err());
        }
    }

    #[test]
    fn old_layouts_and_empty_hidden_keep_defaults() {
        assert!(unavailable().hidden.is_empty());
        for text in [
            ORIGINAL,
            r#"{"version":1,"order":["tools","apps","status"],"hidden":[]}"#,
        ] {
            let workspace = Workspace::new();
            workspace.write(FILE_NAME, text);
            validate_backup(text).unwrap();
            let snapshot = workspace.snapshot();
            assert_eq!(snapshot.order, DEFAULT_ORDER);
            assert!(snapshot.hidden.is_empty());
            assert!(snapshot.writable);
            let before = read_inputs(&workspace.directory).unwrap();
            assert_eq!(
                save_in(
                    &workspace.directory,
                    &snapshot.revision,
                    DEFAULT_ORDER,
                    Vec::new(),
                )
                .unwrap(),
                snapshot
            );
            assert!(read_inputs(&workspace.directory).unwrap() == before);
        }
    }

    #[test]
    fn hidden_only_save_restore_noop_and_conflict() {
        let workspace = Workspace::new();
        let initial = workspace.snapshot();
        let hidden = vec![
            Module::Launcher,
            Module::Search,
            Module::Overview,
            Module::Apps,
            Module::Tray,
            Module::Activity,
            Module::Controls,
        ];
        let first = save_in(
            &workspace.directory,
            &initial.revision,
            DEFAULT_ORDER,
            hidden.clone(),
        )
        .unwrap();
        assert_eq!(first.order, DEFAULT_ORDER);
        assert_eq!(first.hidden, hidden);
        assert_eq!(first, workspace.snapshot());
        assert!(!workspace.directory.join(BACKUP_NAME).exists());
        let fields = inspect(&workspace.directory).unwrap().fields.unwrap();
        assert_eq!(fields.0["version"].get(), "1");
        assert_eq!(
            serde_json::from_str::<Vec<Module>>(fields.0["hidden"].get()).unwrap(),
            hidden
        );
        let first_bytes = fs::read(workspace.directory.join(FILE_NAME)).unwrap();
        let unchanged = read_inputs(&workspace.directory).unwrap();
        assert_eq!(
            save_in(
                &workspace.directory,
                &first.revision,
                DEFAULT_ORDER,
                hidden.clone(),
            )
            .unwrap(),
            first
        );
        assert!(save_in(
            &workspace.directory,
            &initial.revision,
            DEFAULT_ORDER,
            hidden,
        )
        .is_err());
        assert!(read_inputs(&workspace.directory).unwrap() == unchanged);
        let restored = save_in(
            &workspace.directory,
            &first.revision,
            DEFAULT_ORDER,
            Vec::new(),
        )
        .unwrap();
        assert_eq!(restored.order, DEFAULT_ORDER);
        assert!(restored.hidden.is_empty());
        assert_ne!(restored.revision, first.revision);
        assert_eq!(
            fs::read(workspace.directory.join(BACKUP_NAME)).unwrap(),
            first_bytes
        );
        let fields = inspect(&workspace.directory).unwrap().fields.unwrap();
        assert_eq!(fields.0["hidden"].get(), "[]");
    }

    #[test]
    fn duplicate_hidden_save_inputs_leave_files_unchanged() {
        let workspace = Workspace::new();
        let initial = workspace.snapshot();
        assert!(save_in(
            &workspace.directory,
            &initial.revision,
            DEFAULT_ORDER,
            vec![Module::Launcher, Module::Launcher],
        )
        .is_err());
        assert!(!workspace.directory.exists());
        workspace.write(FILE_NAME, ORIGINAL);
        let snapshot = workspace.snapshot();
        let before = read_inputs(&workspace.directory).unwrap();
        assert!(save_in(
            &workspace.directory,
            &snapshot.revision,
            DEFAULT_ORDER,
            vec![Module::Apps, Module::Apps],
        )
        .is_err());
        assert!(read_inputs(&workspace.directory).unwrap() == before);
    }

    #[test]
    fn future_hidden_ids_survive_visibility_order_and_default_saves() {
        let workspace = Workspace::new();
        let extension = r#"{"number":184467440737095516160123456789,"scale":1e99999}"#;
        let original = format!(
            r#"{{"version":1,"order":["tools","apps","status"],"hidden":["future.\u0063lock","builtin.\u0074ray","builtin.clock","plugin.\u6d77\u6e2f"],"extension":{extension}}}"#
        );
        workspace.write(FILE_NAME, &original);
        validate_backup(&original).unwrap();
        let initial = workspace.snapshot();
        assert_eq!(initial.hidden, vec![Module::Tray]);
        assert_eq!(
            serde_json::to_value(&initial).unwrap()["hidden"],
            serde_json::json!(["builtin.tray"])
        );
        let expected_future = [
            r#""future.\u0063lock""#,
            r#""builtin.clock""#,
            r#""plugin.\u6d77\u6e2f""#,
        ];
        for (order, hidden) in [
            (DEFAULT_ORDER, vec![Module::Search]),
            (MOVED, vec![Module::Search]),
            (MOVED, vec![Module::Tray, Module::Controls]),
            (DEFAULT_ORDER, Vec::new()),
        ] {
            let before = workspace.snapshot();
            let before_bytes = fs::read(workspace.directory.join(FILE_NAME)).unwrap();
            let saved = save_in(&workspace.directory, &before.revision, order, hidden.clone())
                .unwrap();
            assert_eq!(saved.order, order);
            assert_eq!(saved.hidden, hidden);
            assert_eq!(saved, workspace.snapshot());
            let fields = inspect(&workspace.directory).unwrap().fields.unwrap();
            let entries = hidden_entries(&fields).unwrap();
            let future: Vec<_> = entries
                .iter()
                .filter(|entry| serde_json::from_str::<Module>(entry.get()).is_err())
                .map(|entry| entry.get())
                .collect();
            assert_eq!(future, expected_future);
            assert_eq!(fields.0["extension"].get(), extension);
            assert_eq!(fields.0["version"].get(), "1");
            assert_eq!(
                fs::read(workspace.directory.join(BACKUP_NAME)).unwrap(),
                before_bytes
            );
        }
        let restored = workspace.snapshot();
        let before = read_inputs(&workspace.directory).unwrap();
        assert_eq!(
            save_in(
                &workspace.directory,
                &restored.revision,
                DEFAULT_ORDER,
                Vec::new(),
            )
            .unwrap(),
            restored
        );
        assert!(read_inputs(&workspace.directory).unwrap() == before);
        assert_eq!(
            serde_json::to_value(&restored).unwrap()["hidden"],
            serde_json::json!([])
        );
    }

    #[test]
    fn invalid_hidden_arrays_and_duplicate_ids_are_rejected() {
        for hidden in [
            "null",
            "true",
            "0",
            r#""builtin.apps""#,
            "{}",
            "[null]",
            "[false]",
            "[1]",
            "[{}]",
            "[[]]",
            r#"[""]"#,
            r#"[" "]"#,
            r#"["future. clock"]"#,
            r#"["future.\u0000clock"]"#,
            r#"["builtin.apps","builtin.apps"]"#,
            r#"["builtin.apps","builtin.\u0061pps"]"#,
            r#"["future.clock","future.\u0063lock"]"#,
        ] {
            let text = format!(
                r#"{{"version":1,"order":["tools","apps","status"],"hidden":{hidden}}}"#
            );
            assert!(decode(&text).is_err(), "accepted {hidden}");
            assert!(validate_backup(&text).is_err(), "accepted backup {hidden}");
        }
    }

    #[test]
    fn invalid_hidden_primary_recovers_hidden_without_writing() {
        let workspace = Workspace::new();
        let backup = r#"{"version":1,"order":["status","tools","apps"],"hidden":["builtin.activity","future.clock"]}"#;
        workspace.write(BACKUP_NAME, backup);
        for primary in [
            None,
            Some("{"),
            Some(r#"{"version":1,"order":["tools","apps","status"],"hidden":null}"#),
            Some(r#"{"version":1,"order":["tools","apps","status"],"hidden":["builtin.apps","builtin.apps"]}"#),
        ] {
            if let Some(text) = primary {
                workspace.write(FILE_NAME, text);
            }
            let before = read_inputs(&workspace.directory).unwrap();
            let recovered = workspace.snapshot();
            assert_eq!(recovered.order, MOVED);
            assert_eq!(recovered.hidden, vec![Module::Activity]);
            assert!(recovered.recovered);
            assert!(!recovered.writable);
            assert!(save_in(
                &workspace.directory,
                &recovered.revision,
                recovered.order,
                recovered.hidden.clone(),
            )
            .is_err());
            assert!(read_inputs(&workspace.directory).unwrap() == before);
            assert_eq!(
                fs::read(workspace.directory.join(BACKUP_NAME)).unwrap(),
                backup.as_bytes()
            );
        }
    }

    #[test]
    fn invalid_hidden_backups_block_hidden_saves() {
        let workspace = Workspace::new();
        workspace.write(
            FILE_NAME,
            r#"{"version":1,"order":["tools","apps","status"],"hidden":["builtin.tray"]}"#,
        );
        for hidden in [
            "null",
            r#"["future.clock","future.clock"]"#,
            r#"["builtin.apps","builtin.apps"]"#,
        ] {
            workspace.write(
                BACKUP_NAME,
                format!(r#"{{"version":1,"order":["tools","apps","status"],"hidden":{hidden}}}"#),
            );
            let before = read_inputs(&workspace.directory).unwrap();
            let snapshot = workspace.snapshot();
            assert_eq!(snapshot.hidden, vec![Module::Tray]);
            assert!(!snapshot.writable);
            assert!(!snapshot.recovered);
            assert!(save_in(
                &workspace.directory,
                &snapshot.revision,
                DEFAULT_ORDER,
                Vec::new(),
            )
            .is_err());
            assert!(read_inputs(&workspace.directory).unwrap() == before);
        }
    }

    #[test]
    fn hidden_saves_respect_read_only_primary_and_backup() {
        for name in [FILE_NAME, BACKUP_NAME] {
            let workspace = Workspace::new();
            workspace.write(FILE_NAME, ORIGINAL);
            workspace.write(BACKUP_NAME, ORIGINAL);
            let path = workspace.directory.join(name);
            let original_permissions = fs::metadata(&path).unwrap().permissions();
            let mut permissions = original_permissions.clone();
            permissions.set_readonly(true);
            fs::set_permissions(&path, permissions).unwrap();
            let before = read_inputs(&workspace.directory).unwrap();
            let snapshot = workspace.snapshot();
            let result = save_in(
                &workspace.directory,
                &snapshot.revision,
                DEFAULT_ORDER,
                vec![Module::Controls],
            );
            let after = read_inputs(&workspace.directory).unwrap();
            fs::set_permissions(&path, original_permissions).unwrap();
            assert!(!snapshot.writable);
            assert!(result.is_err());
            assert!(after == before);
        }
    }

    #[test]
    fn competing_hidden_only_saves_commit_one_snapshot() {
        use std::sync::{Arc, Barrier};

        let workspace = Workspace::new();
        workspace.write(FILE_NAME, ORIGINAL);
        let revision = workspace.snapshot().revision;
        let barrier = Arc::new(Barrier::new(3));
        let mut workers = Vec::new();
        for hidden in [vec![Module::Search], vec![Module::Controls]] {
            let directory = workspace.directory.clone();
            let expected = revision.clone();
            let ready = barrier.clone();
            workers.push(std::thread::spawn(move || {
                ready.wait();
                save_in(&directory, &expected, DEFAULT_ORDER, hidden)
            }));
        }
        barrier.wait();
        let results: Vec<_> = workers
            .into_iter()
            .map(|worker| worker.join().unwrap())
            .collect();
        assert_eq!(results.iter().filter(|result| result.is_ok()).count(), 1);
        assert_eq!(
            fs::read(workspace.directory.join(BACKUP_NAME)).unwrap(),
            ORIGINAL.as_bytes()
        );
        let saved = workspace.snapshot();
        assert_eq!(saved.order, DEFAULT_ORDER);
        assert!(results
            .into_iter()
            .any(|result| result == Ok(saved.clone())));
    }

    #[cfg(windows)]
    #[test]
    fn failed_main_replace_preserves_main_and_valid_backup_then_allows_retry() {
        use std::os::windows::fs::OpenOptionsExt;

        let workspace = Workspace::new();
        workspace.write(FILE_NAME, ORIGINAL);
        let before = workspace.snapshot();
        let reader = OpenOptions::new()
            .read(true)
            .share_mode(3)
            .open(workspace.directory.join(FILE_NAME))
            .unwrap();
        let result = save_in(&workspace.directory, &before.revision, MOVED, Vec::new());
        drop(reader);
        assert!(result.is_err());
        assert_eq!(
            fs::read(workspace.directory.join(FILE_NAME)).unwrap(),
            ORIGINAL.as_bytes()
        );
        assert_eq!(
            fs::read(workspace.directory.join(BACKUP_NAME)).unwrap(),
            ORIGINAL.as_bytes()
        );
        assert!(fs::read_dir(&workspace.directory)
            .unwrap()
            .all(|entry| !entry
                .unwrap()
                .file_name()
                .to_string_lossy()
                .ends_with(".tmp")));
        let refreshed = workspace.snapshot();
        assert_eq!(
            save_in(&workspace.directory, &refreshed.revision, MOVED, Vec::new())
                .unwrap()
                .order,
            MOVED
        );
    }
}
