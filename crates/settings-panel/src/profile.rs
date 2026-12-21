use harbor_widget_layout::Kind;
use std::{
    fs::{self, File, OpenOptions},
    io::{self, Read},
    path::{Component as PathComponent, Path, PathBuf},
};

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Component {
    Clock,
    Calendar,
    CountdownDays,
    Pomodoro,
    TodoAll,
    TodoToday,
    TodoDate,
    Almanac,
    AlmanacDate,
    Moments,
    TaskSeries,
    Subtasks,
}
pub const COMPONENTS: &[Component] = &[
    Component::Clock,
    Component::Calendar,
    Component::CountdownDays,
    Component::Pomodoro,
    Component::TodoAll,
    Component::TodoToday,
    Component::TodoDate,
    Component::Almanac,
    Component::AlmanacDate,
    Component::Moments,
    Component::TaskSeries,
    Component::Subtasks,
];

impl Component {
    pub const fn label(self) -> &'static str {
        match self {
            Self::Clock => "时钟",
            Self::Calendar => "日历",
            Self::CountdownDays => "倒数日",
            Self::Pomodoro => "番茄钟",
            Self::TodoAll => "全部待办",
            Self::TodoToday => "今日待办",
            Self::TodoDate => "指定日期待办",
            Self::Almanac => "黄历（默认窗口）",
            Self::AlmanacDate => "黄历（指定日期）",
            Self::Moments => "时光相册",
            Self::TaskSeries => "重复待办（指定日期）",
            Self::Subtasks => "子任务",
        }
    }
    pub const fn needs_date(self) -> bool {
        matches!(self, Self::TodoDate | Self::AlmanacDate | Self::TaskSeries)
    }
    pub const fn needs_target(self) -> bool {
        self.needs_date() || matches!(self, Self::Clock | Self::Subtasks)
    }
    pub const fn kind(self) -> Kind {
        match self {
            Self::Clock => Kind::Clock,
            Self::Calendar => Kind::Calendar,
            Self::CountdownDays => Kind::CountdownDays,
            Self::Pomodoro => Kind::Pomodoro,
            Self::TodoAll => Kind::TodoAll,
            Self::TodoToday => Kind::TodoToday,
            Self::TodoDate => Kind::TodoDate,
            Self::Almanac | Self::AlmanacDate => Kind::Almanac,
            Self::Moments => Kind::Moments,
            Self::TaskSeries => Kind::TaskSeries,
            Self::Subtasks => Kind::Subtasks,
        }
    }
    pub(crate) const fn file_name(self) -> &'static str {
        match self {
            Self::Clock => "clock-v1.json",
            Self::Calendar => "calendar-v1.json",
            Self::CountdownDays => "countdown-days-v1.json",
            Self::Pomodoro => "pomodoro-v1.json",
            Self::TodoAll => "todo-all-v1.json",
            Self::TodoToday => "todo-today-v1.json",
            Self::TodoDate => "todo-date-v1.json",
            Self::Almanac | Self::AlmanacDate => "almanac-v1.json",
            Self::Moments => "moments-v1.json",
            Self::TaskSeries => "task-series-v1.json",
            Self::Subtasks => "subtask-layout-v1.json",
        }
    }
}

/// LOCALAPPDATA root; all directory suffixes match the existing product readers.
#[derive(Clone, Debug)]
pub struct Profile {
    local: PathBuf,
}
impl Profile {
    pub fn new(local: &Path) -> Result<Self, String> {
        if !local.is_absolute() {
            return Err("LOCALAPPDATA 必须是绝对本地目录。".into());
        }
        for part in local.components() {
            match part {
                PathComponent::ParentDir | PathComponent::CurDir => {
                    return Err("配置目录包含父路径或相对路径。".into())
                }
                PathComponent::Normal(name) => {
                    if name.to_string_lossy().contains('\0') {
                        return Err("配置目录包含无效字符。".into());
                    }
                    #[cfg(windows)]
                    if name
                        .to_string_lossy()
                        .contains([':', '*', '?', '<', '>', '|', '"'])
                        || name.to_string_lossy().ends_with(['.', ' '])
                    {
                        return Err("配置目录包含无效字符。".into());
                    }
                }
                #[cfg(windows)]
                PathComponent::Prefix(prefix) => {
                    if !matches!(
                        prefix.kind(),
                        std::path::Prefix::Disk(_) | std::path::Prefix::VerbatimDisk(_)
                    ) {
                        return Err("配置目录必须是本地盘符路径。".into());
                    }
                }
                _ => {}
            }
        }
        Ok(Self {
            local: local.into(),
        })
    }
    pub fn data_root(&self) -> PathBuf {
        harbor_app_preferences::resolve_data_root(&self.local)
    }
    pub fn startup_directory(&self) -> PathBuf {
        self.data_root().join("Dock")
    }
    pub fn local_app_data(&self) -> &Path {
        &self.local
    }
    pub fn appearance_directory(&self) -> PathBuf {
        self.data_root().join("Appearance")
    }
    pub fn layout_directory(&self, component: Component, date: &str) -> Result<PathBuf, String> {
        if component.needs_date() {
            validate_date(date)?;
        }
        let root = self.data_root();
        Ok(match component {
            Component::TodoAll => root.join("Todo/WidgetLayout/TodoAll"),
            Component::TodoToday => root.join("Todo/WidgetLayout/TodoToday"),
            Component::TodoDate => root
                .join("Todo/WidgetLayout")
                .join(format!("TodoDate-{date}")),
            Component::Almanac => root.join("Almanac/WidgetLayout"),
            Component::AlmanacDate => root
                .join("Almanac/DateInstances")
                .join(date)
                .join("WidgetLayout"),
            Component::Moments => root.join("Moments/WidgetLayout"),
            Component::TaskSeries => root.join("TaskSeries/Date").join(date).join("WidgetLayout"),
            _ => root.join("WidgetLayout"),
        })
    }
    /// Resolve exactly the same identity used by production constructors.
    /// Calendar/Countdown keep their existing style42/layout consumer.
    pub fn style_identity(&self, component: Component, target: &str) -> Result<Option<harbor_widget_style::runtime::Identity>, String> {
        use harbor_widget_style::{Kind as K, runtime::Identity};
        if component.needs_date() { validate_date(target)?; }
        let root = self.data_root();
        let (directory, kind, key) = match component {
            Component::Calendar | Component::CountdownDays => return Ok(None),
            Component::Clock => {
                let base = root.join("Clock");
                let dir = if target.is_empty() || target == "primary" { base } else {
                    let (slot, generation) = target.split_once('/').ok_or("时钟实例格式为 slot-N/generation-G")?;
                    let n: usize = slot.strip_prefix("slot-").ok_or("时钟槽位无效")?.parse().map_err(|_| "时钟槽位无效")?;
                    let g: u32 = generation.strip_prefix("generation-").ok_or("时钟代数无效")?.parse().map_err(|_| "时钟代数无效")?;
                    if !(2..=16).contains(&n) || g == 0 || target != format!("slot-{n}/generation-{g}") { return Err("时钟槽位或代数无效".into()); }
                    base.join("instances").join(slot).join(generation)
                };
                (dir, K::Clock, "primary".to_owned())
            }
            Component::Pomodoro => (root.join("Pomodoro"), K::Pomodoro, "primary".into()),
            Component::TodoAll => (root.join("Todo"), K::TodoAll, "all".into()),
            Component::TodoToday => (root.join("Todo"), K::TodoToday, "today".into()),
            Component::TodoDate => (root.join("Todo"), K::TodoDate, format!("date-{target}")),
            Component::Almanac => (root.join("Almanac"), K::Almanac, "primary".into()),
            Component::AlmanacDate => (root.join("Almanac/DateInstances").join(target), K::Almanac, "primary".into()),
            Component::TaskSeries => (root.join("TaskSeries/Date").join(target), K::TaskSeries, "primary".into()),
            Component::Moments => (root.join("Moments"), K::Moments, "primary".into()),
            Component::Subtasks => {
                let b=target.as_bytes();
                if b.len()!=36 || !b.iter().enumerate().all(|(i,c)| if [8,13,18,23].contains(&i) {*c==b'-'} else {c.is_ascii_hexdigit() && !c.is_ascii_uppercase()}) {
                    return Err("子任务需要精确的父待办小写 UUID".into());
                }
                (root.join("Todo"), K::Subtasks, target.into())
            }
        };
        Ok(Some(Identity::new(&directory, kind, &key)?))
    }
}

pub(crate) fn validate_date(date: &str) -> Result<(), String> {
    let b = date.as_bytes();
    if b.len() != 10
        || b[4] != b'-'
        || b[7] != b'-'
        || !b
            .iter()
            .enumerate()
            .all(|(i, b)| i == 4 || i == 7 || b.is_ascii_digit())
    {
        return Err("请输入有效公历日期 YYYY-MM-DD。".into());
    }
    let year: u32 = date[..4].parse().unwrap();
    let month: usize = date[5..7].parse().unwrap();
    let day: u32 = date[8..].parse().unwrap();
    let leap = year % 4 == 0 && (year % 100 != 0 || year % 400 == 0);
    let lengths = [
        31,
        if leap { 29 } else { 28 },
        31,
        30,
        31,
        30,
        31,
        31,
        30,
        31,
        30,
        31,
    ];
    if year == 0 || !(1..=12).contains(&month) || day == 0 || day > lengths[month - 1] {
        return Err("请输入有效公历日期 YYYY-MM-DD。".into());
    }
    Ok(())
}

fn reparse(metadata: &fs::Metadata) -> bool {
    if metadata.file_type().is_symlink() {
        return true;
    }
    #[cfg(windows)]
    {
        use std::os::windows::fs::MetadataExt;
        metadata.file_attributes() & 0x400 != 0
    }
    #[cfg(not(windows))]
    false
}

pub(crate) fn safe_ancestors(path: &Path) -> Result<(), String> {
    for ancestor in path.ancestors().collect::<Vec<_>>().into_iter().rev() {
        if ancestor.as_os_str().is_empty() {
            continue;
        }
        match fs::symlink_metadata(ancestor) {
            Ok(m) if !m.is_dir() || reparse(&m) => {
                return Err("配置目录类型异常或包含重解析点；只读保留。".into())
            }
            Ok(_) => {}
            Err(e) if e.kind() == io::ErrorKind::NotFound => break,
            Err(e) => return Err(format!("读取配置目录失败：{e}")),
        }
    }
    Ok(())
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub(crate) struct Snapshot {
    pub bytes: Option<Vec<u8>>,
    pub read_only: bool,
}
pub(crate) fn snapshot(path: &Path) -> Result<Snapshot, String> {
    snapshot_limited(path,4096)
}
pub(crate) fn snapshot_limited(path:&Path,limit:u64)->Result<Snapshot,String>{
    safe_ancestors(path.parent().ok_or("配置路径无父目录。")?)?;
    let metadata = match fs::symlink_metadata(path) {
        Ok(m) => m,
        Err(e) if e.kind() == io::ErrorKind::NotFound => {
            return Ok(Snapshot {
                bytes: None,
                read_only: false,
            })
        }
        Err(e) => return Err(format!("读取配置失败：{e}")),
    };
    if !metadata.is_file() || reparse(&metadata) || metadata.len() > limit {
        return Err(format!("配置类型异常、超过 {limit} 字节或包含重解析点；只读保留。"));
    }
    let mut options = OpenOptions::new();
    options.read(true);
    #[cfg(windows)]
    {
        use std::os::windows::fs::OpenOptionsExt;
        options.custom_flags(0x0020_0000);
    }
    let file = options
        .open(path)
        .map_err(|e| format!("读取配置失败：{e}"))?;
    let m = file.metadata().map_err(|e| e.to_string())?;
    if !m.is_file() || reparse(&m) || m.len() > limit {
        return Err("配置文件已变化；只读保留。".into());
    }
    let mut bytes = Vec::new();
    file.take(limit+1)
        .read_to_end(&mut bytes)
        .map_err(|e| e.to_string())?;
    if bytes.len() as u64 > limit {
        return Err(format!("配置超过 {limit} 字节；只读保留。"));
    }
    Ok(Snapshot {
        bytes: Some(bytes),
        read_only: m.permissions().readonly(),
    })
}

/// Serializes panel startup saves. The original startup Store still owns its
/// own file lock and encoding. It has no CAS against older Dock writers.
pub(crate) struct PanelLock {
    _file: File,
}
impl PanelLock {
    pub(crate) fn acquire(directory: &Path) -> Result<Self, String> {
        safe_ancestors(directory)?;
        fs::create_dir_all(directory).map_err(|e| e.to_string())?;
        let path = directory.join(".settings-panel-startup.lock");
        if let Ok(m) = fs::symlink_metadata(&path) {
            if !m.is_file() || reparse(&m) {
                return Err("面板写入锁类型异常。".into());
            }
        }
        let until = std::time::Instant::now() + std::time::Duration::from_millis(250);
        loop {
            let mut options = OpenOptions::new();
            options.read(true).write(true).create(true).truncate(false);
            #[cfg(windows)]
            {
                use std::os::windows::fs::OpenOptionsExt;
                options.share_mode(1).custom_flags(0x0020_0000);
            }
            match options.open(&path) {
                Ok(file) => {
                    #[cfg(unix)]
                    {
                        use std::os::fd::AsRawFd;
                        unsafe extern "C" {
                            fn flock(fd: i32, op: i32) -> i32;
                        }
                        if unsafe { flock(file.as_raw_fd(), 2 | 4) } == 0 {
                            return Ok(Self { _file: file });
                        }
                    }
                    #[cfg(not(unix))]
                    return Ok(Self { _file: file });
                }
                Err(e)
                    if matches!(e.raw_os_error(), Some(32 | 33))
                        || e.kind() == io::ErrorKind::WouldBlock => {}
                Err(e) => return Err(format!("获取面板写入锁失败：{e}")),
            }
            if std::time::Instant::now() >= until {
                return Err("启动设置正忙；请稍后重试。".into());
            }
            std::thread::sleep(std::time::Duration::from_millis(10));
        }
    }
}
