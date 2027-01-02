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
const VERSION: u32 = 2;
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
    #[serde(rename = "builtin.clock")]
    Clock,
    #[serde(rename = "builtin.weather")]
    Weather,
    #[serde(rename = "builtin.resources")]
    Resources,
    #[serde(rename = "builtin.wallpaper")]
    Wallpaper,
    #[serde(rename = "builtin.desktops")]
    Desktops,
}

pub const BUILTIN_MODULES: [Module; 12] = [
    Module::Launcher,
    Module::Search,
    Module::Overview,
    Module::Apps,
    Module::Tray,
    Module::Activity,
    Module::Controls,
    Module::Clock,
    Module::Weather,
    Module::Resources,
    Module::Wallpaper,
    Module::Desktops,
];

#[derive(Clone, Copy, Debug, Eq, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Item {
    pub module: Module,
    pub section: Section,
    pub width: u16,
    pub compact: bool,
}

impl Item {
    pub const fn new(module: Module, section: Section) -> Self {
        Self {
            module,
            section,
            width: 0,
            compact: false,
        }
    }
}

pub const DEFAULT_ITEMS: [Item; 7] = [
    Item::new(Module::Launcher, Section::Tools),
    Item::new(Module::Search, Section::Tools),
    Item::new(Module::Overview, Section::Tools),
    Item::new(Module::Apps, Section::Apps),
    Item::new(Module::Tray, Section::Status),
    Item::new(Module::Activity, Section::Status),
    Item::new(Module::Controls, Section::Status),
];

#[derive(Clone, Debug, Eq, PartialEq, Serialize)]
pub struct Snapshot {
    pub order: Order,
    pub hidden: Vec<Module>,
    pub items: Vec<Item>,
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

#[derive(Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
struct StoredItem {
    module: String,
    section: Section,
    width: u16,
    compact: bool,
}

enum Decoded {
    Missing,
    Current {
        fields: Fields,
        order: Order,
        hidden: Vec<Module>,
        items: Vec<Item>,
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
    items: Vec<Item>,
) -> Result<Snapshot, String> {
    save_in(&layout_directory()?, expected_revision, order, hidden, items)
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
        items: DEFAULT_ITEMS.to_vec(),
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

fn validate_width(width: u16) -> Result<(), String> {
    if width == 0 || (32..=240).contains(&width) {
        Ok(())
    } else {
        Err("Smooth item width must be 0 (automatic) or 32..=240 DIP".into())
    }
}

fn validate_items(items: &[Item]) -> Result<(), String> {
    for (index, item) in items.iter().enumerate() {
        validate_width(item.width)?;
        if items[..index]
            .iter()
            .any(|previous| previous.module == item.module)
        {
            return Err("Smooth item modules must be unique".into());
        }
    }
    Ok(())
}

fn validate_hidden(hidden: &[Module], items: &[Item]) -> Result<(), String> {
    for (index, module) in hidden.iter().enumerate() {
        if hidden[..index].contains(module) {
            return Err("Smooth hidden modules must be unique".into());
        }
        if !items.iter().any(|item| item.module == *module) {
            return Err("Smooth hidden modules must be added items".into());
        }
    }
    Ok(())
}

fn validate_identifier(identifier: &str) -> Result<(), String> {
    if identifier.is_empty()
        || identifier
            .chars()
            .any(|character| character.is_whitespace() || character.is_control())
    {
        return Err(
            "Smooth module IDs must be nonempty without whitespace or control characters".into(),
        );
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
        validate_identifier(&identifier)?;
        if !identifiers.insert(identifier) {
            return Err("Smooth hidden module IDs must be unique".into());
        }
    }
    Ok(entries)
}

fn item_entries(fields: &Fields) -> Result<Vec<Box<RawValue>>, String> {
    let Some(items) = fields.0.get("items") else {
        return Ok(Vec::new());
    };
    let entries: Vec<Box<RawValue>> =
        serde_json::from_str(items.get()).map_err(|error| error.to_string())?;
    let mut identifiers = BTreeSet::new();
    for entry in &entries {
        let item: StoredItem =
            serde_json::from_str(entry.get()).map_err(|error| error.to_string())?;
        validate_identifier(&item.module)?;
        validate_width(item.width)?;
        if !identifiers.insert(item.module) {
            return Err("Smooth item module IDs must be unique".into());
        }
    }
    Ok(entries)
}

fn migrate_v1_items(fields: &mut Fields, hidden: &[Box<RawValue>]) -> Result<(), String> {
    if fields.0.contains_key("items") {
        return Err(
            "Smooth v1 items field conflicts with v2 migration; original files retained".into(),
        );
    }
    let mut entries: Vec<Box<RawValue>> = DEFAULT_ITEMS
        .iter()
        .map(to_raw_value)
        .collect::<Result<_, _>>()
        .map_err(|error| error.to_string())?;
    for entry in hidden {
        let module = serde_json::from_str::<Module>(entry.get()).ok();
        if DEFAULT_ITEMS.iter().any(|item| Some(item.module) == module) {
            continue;
        }
        let item = StoredItem {
            module: serde_json::from_str(entry.get()).map_err(|error| error.to_string())?,
            section: match module {
                Some(Module::Wallpaper | Module::Desktops) => Section::Tools,
                _ => Section::Status,
            },
            width: 0,
            compact: false,
        };
        entries.push(to_raw_value(&item).map_err(|error| error.to_string())?);
    }
    fields.0.insert(
        "items".into(),
        to_raw_value(&entries).map_err(|error| error.to_string())?,
    );
    Ok(())
}

fn merge_items(fields: &Fields, items: &[Item]) -> Result<Vec<Box<RawValue>>, String> {
    let previous = item_entries(fields)?;
    let mut replacements = Vec::new();
    for item in items {
        let existing = previous.iter().find(|entry| {
            serde_json::from_str::<Item>(entry.get())
                .is_ok_and(|existing| existing.module == item.module)
        });
        let mut entry: Fields = match existing {
            Some(existing) => {
                serde_json::from_str(existing.get()).map_err(|error| error.to_string())?
            }
            None => Fields::default(),
        };
        for (name, value) in [
            ("module", to_raw_value(&item.module)),
            ("section", to_raw_value(&item.section)),
            ("width", to_raw_value(&item.width)),
            ("compact", to_raw_value(&item.compact)),
        ] {
            entry
                .0
                .insert(name.into(), value.map_err(|error| error.to_string())?);
        }
        replacements.push(to_raw_value(&entry).map_err(|error| error.to_string())?);
    }
    let mut replacements = replacements.into_iter();
    let mut entries = Vec::new();
    for entry in previous {
        if serde_json::from_str::<Item>(entry.get()).is_ok() {
            if let Some(replacement) = replacements.next() {
                entries.push(replacement);
            }
        } else {
            entries.push(entry);
        }
    }
    entries.extend(replacements);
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
            items,
        } => {
            snapshot.order = order;
            snapshot.hidden = hidden;
            snapshot.items = items;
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
            if let Decoded::Current {
                order,
                hidden,
                items,
                ..
            } = backup
            {
                snapshot.order = order;
                snapshot.hidden = hidden;
                snapshot.items = items;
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
    items: Vec<Item>,
) -> Result<Snapshot, String> {
    validate_order(order)?;
    validate_items(&items)?;
    validate_hidden(&hidden, &items)?;
    let before = inspect(directory)?;
    check_expected(&before, expected_revision)?;
    if before.snapshot.order == order
        && before.snapshot.hidden == hidden
        && before.snapshot.items == items
    {
        return Ok(before.snapshot);
    }
    store::safe_ancestors(directory)?;
    fs::create_dir_all(directory).map_err(|error| error.to_string())?;
    store::safe_ancestors(directory)?;
    let _lock = SaveLock::acquire(directory)?;
    let mut current = inspect(directory)?;
    check_expected(&current, expected_revision)?;
    let mut fields = current.fields.take().unwrap_or_default();
    let mut hidden_entries = hidden_entries(&fields)?;
    hidden_entries.retain(|entry| serde_json::from_str::<Module>(entry.get()).is_err());
    for module in hidden {
        hidden_entries.push(to_raw_value(&module).map_err(|error| error.to_string())?);
    }
    let item_entries = merge_items(&fields, &items)?;
    for (name, value) in [
        ("version", to_raw_value(&VERSION)),
        ("order", to_raw_value(&order)),
        ("hidden", to_raw_value(&hidden_entries)),
        ("items", to_raw_value(&item_entries)),
        ("revision", to_raw_value(&store::nonce())),
    ] {
        fields
            .0
            .insert(name.into(), value.map_err(|error| error.to_string())?);
    }
    let mut text = serde_json::to_string_pretty(&fields).map_err(|error| error.to_string())?;
    text.push('\n');
    validate_backup(&text)?;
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
        return Err(
            "Unsupported or oversized Smooth layout backup; original files retained".into(),
        );
    }
    Ok(())
}

fn decode(text: &str) -> Result<Decoded, String> {
    let mut fields: Fields = serde_json::from_str(text.strip_prefix('\u{feff}').unwrap_or(text))
        .map_err(|error| error.to_string())?;
    let version = fields.0.get("version").ok_or("missing Smooth version")?;
    let legacy = match version.get() {
        "1" => true,
        "2" => false,
        _ => return Ok(Decoded::Unsupported),
    };
    for value in fields.0.values() {
        validate_value(value, 1)?;
    }
    let order: Order =
        serde_json::from_str(fields.0.get("order").ok_or("missing Smooth order")?.get())
            .map_err(|error| error.to_string())?;
    validate_order(order)?;
    if !legacy && (!fields.0.contains_key("hidden") || !fields.0.contains_key("items")) {
        return Err("Smooth v2 requires hidden and items arrays".into());
    }
    let hidden_entries = hidden_entries(&fields)?;
    if legacy {
        migrate_v1_items(&mut fields, &hidden_entries)?;
    }
    let entries = item_entries(&fields)?;
    let identifiers: BTreeSet<String> = entries
        .iter()
        .map(|entry| {
            serde_json::from_str::<StoredItem>(entry.get())
                .map(|item| item.module)
                .map_err(|error| error.to_string())
        })
        .collect::<Result<_, _>>()?;
    for entry in &hidden_entries {
        let identifier: String =
            serde_json::from_str(entry.get()).map_err(|error| error.to_string())?;
        if !identifiers.contains(&identifier) {
            return Err("Smooth hidden module IDs must reference added items".into());
        }
    }
    let hidden = hidden_entries
        .iter()
        .filter_map(|entry| serde_json::from_str::<Module>(entry.get()).ok())
        .collect();
    let items = entries
        .iter()
        .filter_map(|entry| serde_json::from_str::<Item>(entry.get()).ok())
        .collect();
    if let Some(revision) = fields.0.get("revision") {
        serde_json::from_str::<String>(revision.get()).map_err(|error| error.to_string())?;
    }
    Ok(Decoded::Current {
        fields,
        order,
        hidden,
        items,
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

        fn inputs(&self) -> Inputs {
            read_inputs(&self.directory).unwrap()
        }

        fn save(&self, draft: &Snapshot) -> Result<Snapshot, String> {
            save_in(
                &self.directory,
                &draft.revision,
                draft.order,
                draft.hidden.clone(),
                draft.items.clone(),
            )
        }

        fn assert_rejected(&self, draft: &Snapshot) {
            let before = self.inputs();
            assert!(self.save(draft).is_err());
            assert!(self.inputs() == before);
        }
    }

    impl Drop for Workspace {
        fn drop(&mut self) {
            let _ = fs::remove_dir_all(&self.directory);
        }
    }

    fn v2(items: &str, hidden: &str) -> String {
        format!(
            r#"{{"version":2,"order":["tools","apps","status"],"hidden":{hidden},"items":{items}}}"#
        )
    }

    fn assert_bad_layout(text: &str) {
        assert!(validate_backup(text).is_err(), "accepted backup {text}");
        let workspace = Workspace::new();
        workspace.write(FILE_NAME, text);
        workspace.write(BACKUP_NAME, ORIGINAL);
        let recovered = workspace.snapshot();
        assert!(!recovered.writable, "accepted primary {text}");
        workspace.assert_rejected(&recovered);
        assert_eq!(
            fs::read(workspace.directory.join(FILE_NAME)).unwrap(),
            text.as_bytes()
        );
        assert_eq!(
            fs::read(workspace.directory.join(BACKUP_NAME)).unwrap(),
            ORIGINAL.as_bytes()
        );
    }

    #[test]
    fn all_modules_use_stable_ids_and_items_use_camel_case_fields() {
        let identifiers = [
            "builtin.launcher",
            "builtin.search",
            "builtin.overview",
            "builtin.apps",
            "builtin.tray",
            "builtin.activity",
            "builtin.controls",
            "builtin.clock",
            "builtin.weather",
            "builtin.resources",
            "builtin.wallpaper",
            "builtin.desktops",
        ];
        for (module, identifier) in BUILTIN_MODULES.into_iter().zip(identifiers) {
            let encoded = serde_json::to_string(&module).unwrap();
            assert_eq!(encoded, format!("\"{identifier}\""));
            assert_eq!(serde_json::from_str::<Module>(&encoded).unwrap(), module);
        }
        let item = Item {
            width: 96,
            compact: true,
            ..Item::new(Module::Clock, Section::Tools)
        };
        let encoded = serde_json::to_string(&item).unwrap();
        assert_eq!(
            encoded,
            r#"{"module":"builtin.clock","section":"tools","width":96,"compact":true}"#
        );
        assert_eq!(serde_json::from_str::<Item>(&encoded).unwrap(), item);
        let snapshot = Snapshot {
            items: vec![item],
            ..unavailable()
        };
        assert_eq!(
            serde_json::to_value(&snapshot).unwrap()["items"],
            serde_json::json!([{
                "module":"builtin.clock", "section":"tools", "width":96, "compact":true
            }])
        );
        for invalid in [r#""launcher""#, r#""builtin.future""#, "null", "1"] {
            assert!(serde_json::from_str::<Module>(invalid).is_err());
        }
    }

    #[test]
    fn defaults_add_only_the_seven_legacy_modules() {
        let snapshot = unavailable();
        assert_eq!(snapshot.items, DEFAULT_ITEMS);
        assert_eq!(snapshot.order, DEFAULT_ORDER);
        assert!(snapshot.hidden.is_empty());
        assert_eq!(snapshot.items.len(), 7);
        for (index, item) in snapshot.items.iter().enumerate() {
            assert_eq!(item.module, BUILTIN_MODULES[index]);
            assert_eq!(item.width, 0);
            assert!(!item.compact);
            assert_eq!(
                item.section,
                match index {
                    0..=2 => Section::Tools,
                    3 => Section::Apps,
                    _ => Section::Status,
                }
            );
        }
        for module in &BUILTIN_MODULES[7..] {
            assert!(!snapshot.items.iter().any(|item| item.module == *module));
        }
    }

    #[test]
    fn accepts_exactly_the_six_section_permutations() {
        let mut accepted = 0;
        for first in DEFAULT_ORDER {
            for second in DEFAULT_ORDER {
                for third in DEFAULT_ORDER {
                    let order = [first, second, third];
                    let expected = first != second && first != third && second != third;
                    assert_eq!(validate_order(order).is_ok(), expected);
                    accepted += usize::from(expected);
                    if expected {
                        let workspace = Workspace::new();
                        let text = format!(
                            r#"{{"version":1,"order":{},"hidden":["builtin.tray"]}}"#,
                            serde_json::to_string(&order).unwrap()
                        );
                        workspace.write(FILE_NAME, &text);
                        let snapshot = workspace.snapshot();
                        assert_eq!(snapshot.order, order);
                        assert_eq!(snapshot.items, DEFAULT_ITEMS);
                        assert_eq!(snapshot.hidden, vec![Module::Tray]);
                        assert_eq!(workspace.save(&snapshot).unwrap(), snapshot);
                        assert_eq!(
                            fs::read(workspace.directory.join(FILE_NAME)).unwrap(),
                            text.as_bytes()
                        );
                        assert!(!workspace.directory.join(BACKUP_NAME).exists());
                    }
                }
            }
        }
        assert_eq!(accepted, 6);
        for order in [
            "[]",
            r#"["tools","apps"]"#,
            r#"["tools","apps","status","tools"]"#,
            r#"["tools","apps","unknown"]"#,
            r#"["tools","tools","status"]"#,
        ] {
            assert_bad_layout(&format!(r#"{{"version":1,"order":{order}}}"#));
        }
    }

    #[test]
    fn missing_load_and_default_save_leave_directory_absent() {
        let workspace = Workspace::new();
        let snapshot = workspace.snapshot();
        assert!(snapshot.writable);
        assert!(!snapshot.recovered);
        assert_eq!(snapshot.items, DEFAULT_ITEMS);
        assert_eq!(workspace.save(&snapshot).unwrap(), snapshot);
        assert!(!workspace.directory.exists());
        let mut invalid = snapshot;
        invalid.order = [Section::Tools; 3];
        workspace.assert_rejected(&invalid);
        assert!(!workspace.directory.exists());
    }

    #[test]
    fn v1_noop_is_byte_exact_and_first_edit_backs_up_original_before_upgrading() {
        for hidden in ["", r#", "hidden":[]"#] {
            let workspace = Workspace::new();
            let original = format!(
                "\u{feff}{{ \"version\":1, \"order\":[\"status\",\"tools\",\"apps\"]{hidden} }}\n"
            );
            workspace.write(FILE_NAME, &original);
            validate_backup(&original).unwrap();
            let snapshot = workspace.snapshot();
            assert_eq!(snapshot.order, MOVED);
            assert!(snapshot.hidden.is_empty());
            let before = workspace.inputs();
            assert_eq!(workspace.save(&snapshot).unwrap(), snapshot);
            assert!(workspace.inputs() == before);
            let mut draft = snapshot;
            draft.items[0].width = 80;
            draft.items[0].compact = true;
            let saved = workspace.save(&draft).unwrap();
            assert_eq!(saved.order, MOVED);
            assert_eq!(saved.items, draft.items);
            assert_eq!(saved, workspace.snapshot());
            assert_eq!(
                fs::read(workspace.directory.join(BACKUP_NAME)).unwrap(),
                original.as_bytes()
            );
            let state = inspect(&workspace.directory).unwrap();
            assert_eq!(state.fields.unwrap().0["version"].get(), "2");
        }
    }

    #[test]
    fn v1_hidden_future_ids_migrate_to_added_hidden_items_without_losing_compatibility_fields() {
        let workspace = Workspace::new();
        let extension = r#"{ "big":184467440737095516160123456789, "exponent":1e99999, "text":"\u6d77\u6e2f" }"#;
        let modules = r#"[{"id":"future.clock","options":{"value":9007199254740993123456789}}]"#;
        let original = format!(
            r#"{{"version":1,"order":["status","tools","apps"],"hidden":["future.\u0063lock","builtin.tray","builtin.\u0063lock","builtin.wallpaper","builtin.desktops"],"extension":{extension},"modules":{modules}}}"#
        );
        workspace.write(FILE_NAME, &original);
        let initial = workspace.snapshot();
        assert_eq!(initial.order, MOVED);
        assert_eq!(
            initial.hidden,
            vec![
                Module::Tray,
                Module::Clock,
                Module::Wallpaper,
                Module::Desktops
            ]
        );
        for module in &initial.hidden {
            assert!(initial.items.iter().any(|item| item.module == *module));
        }
        for module in [Module::Weather, Module::Resources] {
            assert!(!initial.items.iter().any(|item| item.module == module));
        }
        let before = workspace.inputs();
        assert_eq!(workspace.save(&initial).unwrap(), initial);
        assert!(workspace.inputs() == before);
        let mut draft = initial;
        draft.items[0].compact = true;
        let saved = workspace.save(&draft).unwrap();
        assert_eq!(saved.order, MOVED);
        assert_eq!(saved.hidden, draft.hidden);
        assert_eq!(saved.items, draft.items);
        let state = inspect(&workspace.directory).unwrap();
        let fields = state.fields.unwrap();
        assert_eq!(fields.0["extension"].get(), extension);
        assert_eq!(fields.0["modules"].get(), modules);
        assert_eq!(
            hidden_entries(&fields).unwrap()[0].get(),
            r#""future.\u0063lock""#
        );
        assert_eq!(item_entries(&fields).unwrap().len(), saved.items.len() + 1);
        assert_eq!(
            fs::read(workspace.directory.join(BACKUP_NAME)).unwrap(),
            original.as_bytes()
        );
    }

    #[test]
    fn v1_reserved_items_collision_is_rejected_instead_of_overwritten() {
        for items in ["[]", "null", r#"{"legacyOption":true}"#] {
            assert_bad_layout(&format!(
                r#"{{"version":1,"order":["tools","apps","status"],"items":{items}}}"#
            ));
        }
    }

    #[test]
    fn any_builtin_can_be_added_hidden_removed_and_readded_in_another_section() {
        for module in BUILTIN_MODULES {
            let workspace = Workspace::new();
            let mut draft = workspace.snapshot();
            draft.items = vec![Item::new(module, Section::Status)];
            draft.hidden = vec![module];
            let first = workspace.save(&draft).unwrap();
            assert_eq!(first.items, draft.items);
            assert_eq!(first.hidden, vec![module]);
            let mut draft = first;
            draft.items.clear();
            draft.hidden.clear();
            let empty = workspace.save(&draft).unwrap();
            assert!(empty.items.is_empty());
            assert!(empty.hidden.is_empty());
            assert_eq!(empty, workspace.snapshot());
            let mut draft = empty;
            draft.items.push(Item {
                width: 240,
                compact: true,
                ..Item::new(module, Section::Tools)
            });
            let added = workspace.save(&draft).unwrap();
            assert_eq!(added.items, draft.items);
            assert!(added.hidden.is_empty());
            assert_eq!(added, workspace.snapshot());
        }
    }

    #[test]
    fn explicit_empty_v2_stays_empty_and_does_not_restore_defaults() {
        let workspace = Workspace::new();
        let mut draft = workspace.snapshot();
        draft.items.clear();
        let saved = workspace.save(&draft).unwrap();
        assert!(saved.items.is_empty());
        assert!(!workspace.directory.join(BACKUP_NAME).exists());
        let before = workspace.inputs();
        assert_eq!(workspace.save(&saved).unwrap(), saved);
        assert!(workspace.inputs() == before);
        let state = inspect(&workspace.directory).unwrap();
        let fields = state.fields.unwrap();
        assert_eq!(fields.0["version"].get(), "2");
        assert_eq!(fields.0["items"].get(), "[]");
        assert_eq!(fields.0["hidden"].get(), "[]");
    }

    #[test]
    fn item_order_is_preserved_independently_of_global_section_order() {
        let workspace = Workspace::new();
        let mut draft = workspace.snapshot();
        draft.order = MOVED;
        draft.items = vec![
            Item::new(Module::Tray, Section::Tools),
            Item::new(Module::Launcher, Section::Status),
            Item::new(Module::Clock, Section::Tools),
            Item::new(Module::Apps, Section::Status),
            Item::new(Module::Controls, Section::Tools),
        ];
        let saved = workspace.save(&draft).unwrap();
        assert_eq!(saved.items, draft.items);
        assert_eq!(saved.order, MOVED);
        let tools: Vec<_> = saved
            .items
            .iter()
            .filter(|item| item.section == Section::Tools)
            .map(|item| item.module)
            .collect();
        assert_eq!(tools, vec![Module::Tray, Module::Clock, Module::Controls]);
        let mut draft = saved;
        draft.order = DEFAULT_ORDER;
        let saved = workspace.save(&draft).unwrap();
        assert_eq!(saved.items, draft.items);
        assert_eq!(saved.order, DEFAULT_ORDER);
    }

    #[test]
    fn width_boundaries_and_compact_changes_round_trip() {
        let workspace = Workspace::new();
        for width in [0, 32, 96, 240] {
            for compact in [false, true] {
                let mut draft = workspace.snapshot();
                draft.items = vec![Item {
                    width,
                    compact,
                    ..Item::new(Module::Weather, Section::Apps)
                }];
                let saved = workspace.save(&draft).unwrap();
                assert_eq!(saved.items, draft.items);
                assert_eq!(saved, workspace.snapshot());
            }
        }
        for width in [1, 31, 241, u16::MAX] {
            let mut draft = workspace.snapshot();
            draft.items[0].width = width;
            workspace.assert_rejected(&draft);
        }
    }

    #[test]
    fn invalid_typed_items_and_hidden_inputs_do_not_create_or_modify_layouts() {
        for populated in [false, true] {
            let workspace = Workspace::new();
            if populated {
                workspace.write(FILE_NAME, ORIGINAL);
                workspace.write(BACKUP_NAME, ORIGINAL);
            }
            let initial = workspace.snapshot();
            let mut draft = initial.clone();
            draft.items.push(Item::new(Module::Apps, Section::Tools));
            workspace.assert_rejected(&draft);
            let mut draft = initial.clone();
            draft.hidden = vec![Module::Apps, Module::Apps];
            workspace.assert_rejected(&draft);
            let mut draft = initial.clone();
            draft.hidden = vec![Module::Clock];
            workspace.assert_rejected(&draft);
            let mut draft = initial.clone();
            draft.items.clear();
            draft.hidden = vec![Module::Apps];
            workspace.assert_rejected(&draft);
            let mut draft = initial;
            draft.items[0].width = 31;
            workspace.assert_rejected(&draft);
            if !populated {
                assert!(!workspace.directory.exists());
            }
        }
    }

    #[test]
    fn unknown_items_and_options_survive_reorder_remove_all_and_reset() {
        let workspace = Workspace::new();
        let extension = r#"{ "number":184467440737095516160123456789, "scale":1e99999 }"#;
        let options = r#"{"huge":9007199254740993123456789,"text":"\u6d77\u6e2f"}"#;
        let future = format!(
            r#"{{ "module":"plugin.\u6d77\u6e2f", "section":"apps", "width":64, "compact":true, "options":{extension} }}"#
        );
        let original = format!(
            r#"{{"version":2,"order":["status","tools","apps"],"hidden":["plugin.\u6d77\u6e2f","builtin.launcher"],"items":[{{"module":"builtin.launcher","section":"tools","width":0,"compact":false,"options":{options}}},{future},{{"module":"builtin.apps","section":"apps","width":0,"compact":false}}],"extension":{extension}}}"#
        );
        workspace.write(FILE_NAME, &original);
        validate_backup(&original).unwrap();
        let mut draft = workspace.snapshot();
        assert_eq!(draft.items.len(), 2);
        assert_eq!(draft.hidden, vec![Module::Launcher]);
        draft.items.swap(0, 1);
        draft.items[1].width = 120;
        draft.items[1].compact = true;
        let saved = workspace.save(&draft).unwrap();
        assert_eq!(saved.items, draft.items);
        let fields = inspect(&workspace.directory).unwrap().fields.unwrap();
        assert_eq!(fields.0["extension"].get(), extension);
        let entries = item_entries(&fields).unwrap();
        assert_eq!(entries[1].get(), future);
        let launcher: Fields = serde_json::from_str(entries[2].get()).unwrap();
        assert_eq!(launcher.0["options"].get(), options);
        let mut draft = saved;
        draft.items.clear();
        draft.hidden.clear();
        let empty = workspace.save(&draft).unwrap();
        assert!(empty.items.is_empty());
        assert!(empty.hidden.is_empty());
        let fields = inspect(&workspace.directory).unwrap().fields.unwrap();
        let entries = item_entries(&fields).unwrap();
        assert_eq!(entries.len(), 1);
        assert_eq!(entries[0].get(), future);
        assert_eq!(
            hidden_entries(&fields).unwrap()[0].get(),
            r#""plugin.\u6d77\u6e2f""#
        );
        let mut draft = empty;
        draft.order = DEFAULT_ORDER;
        draft.items = DEFAULT_ITEMS.to_vec();
        let reset = workspace.save(&draft).unwrap();
        assert_eq!(reset.items, DEFAULT_ITEMS);
        assert!(reset.hidden.is_empty());
        let fields = inspect(&workspace.directory).unwrap().fields.unwrap();
        assert_eq!(item_entries(&fields).unwrap()[0].get(), future);
        assert_eq!(fields.0["extension"].get(), extension);
    }

    #[test]
    fn malformed_item_shapes_and_known_or_unknown_duplicates_are_rejected() {
        for items in [
            "null",
            "true",
            "0",
            "{}",
            r#""builtin.apps""#,
            "[null]",
            "[false]",
            "[1]",
            "[[]]",
            "[{}]",
            r#"[{"module":"builtin.apps"}]"#,
            r#"[{"module":"","section":"tools","width":0,"compact":false}]"#,
            r#"[{"module":"future. clock","section":"tools","width":0,"compact":false}]"#,
            r#"[{"module":"future.\u0000clock","section":"tools","width":0,"compact":false}]"#,
            r#"[{"module":"builtin.apps","section":"other","width":0,"compact":false}]"#,
            r#"[{"module":"builtin.apps","section":"tools","width":-1,"compact":false}]"#,
            r#"[{"module":"builtin.apps","section":"tools","width":1,"compact":false}]"#,
            r#"[{"module":"builtin.apps","section":"tools","width":31,"compact":false}]"#,
            r#"[{"module":"builtin.apps","section":"tools","width":241,"compact":false}]"#,
            r#"[{"module":"builtin.apps","section":"tools","width":65536,"compact":false}]"#,
            r#"[{"module":"builtin.apps","section":"tools","width":32.5,"compact":false}]"#,
            r#"[{"module":"builtin.apps","section":"tools","width":"64","compact":false}]"#,
            r#"[{"module":"builtin.apps","section":"tools","width":0,"compact":1}]"#,
            r#"[{"module":"builtin.apps","section":"tools","width":0,"compact":null}]"#,
            r#"[{"module":"future.clock","section":"tools","width":999,"compact":false}]"#,
            r#"[{"module":"builtin.apps","section":"tools","width":0,"compact":false},{"module":"builtin.\u0061pps","section":"status","width":0,"compact":false}]"#,
            r#"[{"module":"future.clock","section":"tools","width":0,"compact":false},{"module":"future.\u0063lock","section":"status","width":0,"compact":false}]"#,
        ] {
            assert_bad_layout(&v2(items, "[]"));
        }
    }

    #[test]
    fn invalid_hidden_shapes_duplicates_and_unadded_references_are_rejected() {
        let items = serde_json::to_string(&DEFAULT_ITEMS).unwrap();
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
            r#"["builtin.apps","builtin.\u0061pps"]"#,
            r#"["future.clock","future.\u0063lock"]"#,
        ] {
            assert_bad_layout(&v2(&items, hidden));
            assert_bad_layout(&format!(
                r#"{{"version":1,"order":["tools","apps","status"],"hidden":{hidden}}}"#
            ));
        }
        for hidden in [r#"["builtin.clock"]"#, r#"["future.clock"]"#] {
            assert_bad_layout(&v2(&items, hidden));
        }
        assert_bad_layout(&v2("[]", r#"["builtin.apps"]"#));
    }

    #[test]
    fn v2_requires_explicit_items_hidden_and_all_item_fields() {
        for text in [
            r#"{"version":2,"order":["tools","apps","status"]}"#,
            r#"{"version":2,"order":["tools","apps","status"],"hidden":[]}"#,
            r#"{"version":2,"order":["tools","apps","status"],"items":[]}"#,
            r#"{"version":2,"order":["tools","apps","status"],"items":[],"hidden":[],"revision":1}"#,
        ] {
            assert_bad_layout(text);
        }
        for missing in ["module", "section", "width", "compact"] {
            let mut value =
                serde_json::to_value(Item::new(Module::Clock, Section::Status)).unwrap();
            value.as_object_mut().unwrap().remove(missing);
            assert_bad_layout(&v2(&format!("[{value}]"), "[]"));
        }
    }

    #[test]
    fn duplicate_keys_at_any_depth_and_excessive_nesting_are_rejected() {
        for text in [
            r#"{"version":1,"order":["tools","apps","status"],"ord\u0065r":["status","tools","apps"]}"#,
            r#"{"version":1,"order":["tools","apps","status"],"unknown":[{"key":1,"k\u0065y":2}]}"#,
            r#"{"version":1,"order":["tools","apps","status"],"hidden":[],"hidd\u0065n":[]}"#,
            r#"{"version":2,"order":["tools","apps","status"],"hidden":[],"items":[],"it\u0065ms":[]}"#,
        ] {
            assert_bad_layout(text);
        }
        for item in [
            r#"{"module":"builtin.clock","mod\u0075le":"builtin.weather","section":"tools","width":0,"compact":false}"#,
            r#"{"module":"builtin.clock","section":"tools","width":0,"w\u0069dth":64,"compact":false}"#,
            r#"{"module":"future.clock","section":"tools","width":0,"compact":false,"options":{"key":1,"k\u0065y":2}}"#,
        ] {
            assert_bad_layout(&v2(&format!("[{item}]"), "[]"));
        }
        let nested = format!(
            "{}0{}",
            "[".repeat(MAX_DEPTH + 1),
            "]".repeat(MAX_DEPTH + 1)
        );
        assert_bad_layout(&format!(
            r#"{{"version":1,"order":["tools","apps","status"],"unknown":{nested}}}"#
        ));
    }

    #[test]
    fn backup_validator_accepts_v1_v2_bom_and_unknown_options() {
        let future = r#"[{"module":"future.clock","section":"status","width":32,"compact":false,"options":{"number":184467440737095516160123456789}}]"#;
        for text in [
            ORIGINAL.to_owned(),
            v2("[]", "[]"),
            v2(future, r#"["future.clock"]"#),
            format!("\u{feff}{}", v2("[]", "[]")),
        ] {
            validate_backup(&text).unwrap();
        }
        for version in ["3", "4294967296", "184467440737095516160123456789"] {
            assert!(validate_backup(&format!(
                r#"{{"version":{version},"order":["tools","apps","status"],"items":[],"hidden":[]}}"#
            ))
            .is_err());
        }
        let oversized = format!("{ORIGINAL}{}", " ".repeat(store::MAX_BYTES));
        assert!(validate_backup(&oversized).is_err());
    }

    #[test]
    fn save_round_trip_backup_noop_stale_and_aba_revision_checks() {
        let workspace = Workspace::new();
        let mut draft = workspace.snapshot();
        draft.order = MOVED;
        let first = workspace.save(&draft).unwrap();
        let first_bytes = fs::read(workspace.directory.join(FILE_NAME)).unwrap();
        assert_eq!(first, workspace.snapshot());
        let mut draft = first.clone();
        draft.order = DEFAULT_ORDER;
        let second = workspace.save(&draft).unwrap();
        assert_eq!(
            fs::read(workspace.directory.join(BACKUP_NAME)).unwrap(),
            first_bytes
        );
        workspace.assert_rejected(&first);
        let before = workspace.inputs();
        assert_eq!(workspace.save(&second).unwrap(), second);
        assert!(workspace.inputs() == before);
        let mut draft = second;
        draft.order = MOVED;
        let third = workspace.save(&draft).unwrap();
        assert_ne!(first.revision, third.revision);
        assert_eq!(first.items, third.items);
        workspace.assert_rejected(&first);
    }

    #[test]
    fn revisions_bind_directory_primary_backup_and_noop_requests() {
        let workspace = Workspace::new();
        let other = Workspace::new();
        other.assert_rejected(&workspace.snapshot());
        assert!(!other.directory.exists());
        workspace.write(FILE_NAME, ORIGINAL);
        let before = workspace.snapshot();
        workspace.write(FILE_NAME, format!("{ORIGINAL}\n"));
        workspace.assert_rejected(&before);
        let before = workspace.snapshot();
        workspace.write(BACKUP_NAME, ORIGINAL);
        workspace.assert_rejected(&before);
        assert_eq!(
            fs::read(workspace.directory.join(FILE_NAME)).unwrap(),
            format!("{ORIGINAL}\n").as_bytes()
        );
    }

    #[test]
    fn corrupt_or_missing_primary_recovers_v1_and_v2_items_without_writing() {
        let item = Item {
            width: 72,
            compact: true,
            ..Item::new(Module::Resources, Section::Tools)
        };
        let current = v2(
            &serde_json::to_string(&vec![item]).unwrap(),
            r#"["builtin.resources"]"#,
        );
        for backup in [ORIGINAL, current.as_str()] {
            for primary in [
                None,
                Some(b"{".as_slice()),
                Some(b"\xff".as_slice()),
                Some(br#"{"version":2,"order":["tools","apps","status"],"items":[],"hidden":["builtin.apps"]}"#.as_slice()),
            ] {
                let workspace = Workspace::new();
                workspace.write(BACKUP_NAME, backup);
                if let Some(bytes) = primary {
                    workspace.write(FILE_NAME, bytes);
                }
                let recovered = workspace.snapshot();
                assert!(recovered.recovered);
                assert!(!recovered.writable);
                if backup == ORIGINAL {
                    assert_eq!(recovered.items, DEFAULT_ITEMS);
                    assert!(recovered.hidden.is_empty());
                } else {
                    assert_eq!(recovered.items, vec![item]);
                    assert_eq!(recovered.hidden, vec![Module::Resources]);
                }
                workspace.assert_rejected(&recovered);
            }
        }
    }

    #[test]
    fn unsupported_primary_never_uses_an_older_backup() {
        let workspace = Workspace::new();
        workspace.write(BACKUP_NAME, ORIGINAL);
        for version in ["3", "4294967296", "184467440737095516160123456789"] {
            workspace.write(
                FILE_NAME,
                format!(r#"{{"version":{version},"order":["status","tools","apps"]}}"#),
            );
            let snapshot = workspace.snapshot();
            assert_eq!(snapshot.order, DEFAULT_ORDER);
            assert_eq!(snapshot.items, DEFAULT_ITEMS);
            assert!(!snapshot.writable);
            assert!(!snapshot.recovered);
            workspace.assert_rejected(&snapshot);
        }
    }

    #[test]
    fn damaged_primary_and_invalid_or_future_backups_are_preserved() {
        let workspace = Workspace::new();
        workspace.write(FILE_NAME, "{");
        let snapshot = workspace.snapshot();
        assert!(!snapshot.writable);
        assert!(!snapshot.recovered);
        workspace.assert_rejected(&snapshot);
        workspace.write(FILE_NAME, ORIGINAL);
        for backup in [
            "{",
            r#"{"version":3,"order":[]}"#,
            r#"{"version":2,"order":["tools","apps","status"],"items":[],"hidden":["builtin.apps"]}"#,
            r#"{"version":1,"order":["tools","apps","status"],"items":[]}"#,
        ] {
            workspace.write(BACKUP_NAME, backup);
            let snapshot = workspace.snapshot();
            assert!(!snapshot.writable);
            assert!(!snapshot.recovered);
            let mut draft = snapshot;
            draft.items.clear();
            workspace.assert_rejected(&draft);
        }
    }

    #[test]
    fn read_only_primary_and_backup_block_item_saves() {
        for name in [FILE_NAME, BACKUP_NAME] {
            let workspace = Workspace::new();
            workspace.write(FILE_NAME, ORIGINAL);
            workspace.write(BACKUP_NAME, ORIGINAL);
            let path = workspace.directory.join(name);
            let original_permissions = fs::metadata(&path).unwrap().permissions();
            let mut permissions = original_permissions.clone();
            permissions.set_readonly(true);
            fs::set_permissions(&path, permissions).unwrap();
            let before = workspace.inputs();
            let mut draft = workspace.snapshot();
            draft.items.clear();
            let result = workspace.save(&draft);
            let after = workspace.inputs();
            fs::set_permissions(&path, original_permissions).unwrap();
            assert!(!draft.writable);
            assert!(result.is_err());
            assert!(after == before);
        }
    }

    #[test]
    fn oversized_inputs_and_oversized_encoded_migration_leave_original_files_unchanged() {
        let workspace = Workspace::new();
        workspace.write(FILE_NAME, vec![b' '; store::MAX_BYTES + 1]);
        let snapshot = workspace.snapshot();
        assert!(!snapshot.writable);
        workspace.assert_rejected(&snapshot);
        assert_eq!(
            fs::metadata(workspace.directory.join(FILE_NAME))
                .unwrap()
                .len(),
            store::MAX_BYTES as u64 + 1
        );
        let original = format!(
            r#"{{"version":1,"order":["tools","apps","status"],"extension":"{}"}}"#,
            "x".repeat(store::MAX_BYTES - 200)
        );
        assert!(original.len() <= store::MAX_BYTES);
        validate_backup(&original).unwrap();
        workspace.write(FILE_NAME, &original);
        workspace.write(BACKUP_NAME, ORIGINAL);
        let mut draft = workspace.snapshot();
        assert!(draft.writable);
        draft.order = MOVED;
        workspace.assert_rejected(&draft);
        assert_eq!(
            fs::read(workspace.directory.join(FILE_NAME)).unwrap(),
            original.as_bytes()
        );
    }

    #[test]
    fn non_regular_layout_and_lock_paths_are_rejected() {
        for name in [FILE_NAME, BACKUP_NAME] {
            let workspace = Workspace::new();
            fs::create_dir_all(workspace.directory.join(name)).unwrap();
            let snapshot = workspace.snapshot();
            assert!(!snapshot.writable);
            workspace.assert_rejected(&snapshot);
        }
        let workspace = Workspace::new();
        workspace.write(FILE_NAME, ORIGINAL);
        fs::create_dir_all(workspace.directory.join(".smooth-layout-save.lock")).unwrap();
        let mut draft = workspace.snapshot();
        draft.items.clear();
        workspace.assert_rejected(&draft);
    }

    #[test]
    fn held_save_lock_preserves_primary_and_backup() {
        let workspace = Workspace::new();
        workspace.write(FILE_NAME, ORIGINAL);
        workspace.write(BACKUP_NAME, ORIGINAL);
        let mut draft = workspace.snapshot();
        draft.items.clear();
        let lock = SaveLock::acquire(&workspace.directory).unwrap();
        workspace.assert_rejected(&draft);
        drop(lock);
        assert!(workspace.save(&draft).unwrap().items.is_empty());
    }

    #[test]
    fn competing_item_only_saves_commit_one_complete_snapshot() {
        use std::sync::{Arc, Barrier};

        let workspace = Workspace::new();
        workspace.write(FILE_NAME, ORIGINAL);
        let revision = workspace.snapshot().revision;
        let barrier = Arc::new(Barrier::new(3));
        let mut workers = Vec::new();
        for module in [Module::Weather, Module::Clock] {
            let directory = workspace.directory.clone();
            let expected = revision.clone();
            let ready = barrier.clone();
            workers.push(std::thread::spawn(move || {
                ready.wait();
                save_in(
                    &directory,
                    &expected,
                    DEFAULT_ORDER,
                    vec![module],
                    vec![Item::new(module, Section::Tools)],
                )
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
    fn failed_main_replace_preserves_valid_backup_and_allows_refreshed_retry() {
        use std::os::windows::fs::OpenOptionsExt;

        let workspace = Workspace::new();
        workspace.write(FILE_NAME, ORIGINAL);
        let mut draft = workspace.snapshot();
        draft.items.clear();
        let reader = OpenOptions::new()
            .read(true)
            .share_mode(3)
            .open(workspace.directory.join(FILE_NAME))
            .unwrap();
        let result = workspace.save(&draft);
        drop(reader);
        assert!(result.is_err());
        for name in [FILE_NAME, BACKUP_NAME] {
            assert_eq!(
                fs::read(workspace.directory.join(name)).unwrap(),
                ORIGINAL.as_bytes()
            );
        }
        assert!(fs::read_dir(&workspace.directory)
            .unwrap()
            .all(|entry| !entry
                .unwrap()
                .file_name()
                .to_string_lossy()
                .ends_with(".tmp")));
        let mut draft = workspace.snapshot();
        draft.items.clear();
        assert!(workspace.save(&draft).unwrap().items.is_empty());
    }
}
