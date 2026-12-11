//! Stable Win32 child-control IDs for UI automation and integration tests.

pub const TASK_LIST: u32 = 0x5101;
pub const TITLE_EDIT: u32 = 0x5102;
pub const NOTES_EDIT: u32 = 0x5103;
pub const DATE_EDIT: u32 = 0x5104;
/// Reminder offset from the present, in minutes; an empty edit clears it.
pub const REMINDER_MINUTES_EDIT: u32 = 0x5105;
pub const STATUS: u32 = 0x5106;
pub const VIEW_HEADING: u32 = 0x5107;
pub const TITLE_LABEL: u32 = 0x5108;
pub const NOTES_LABEL: u32 = 0x5109;
pub const DATE_LABEL: u32 = 0x510a;
pub const REMINDER_LABEL: u32 = 0x510b;
pub const ID_HINT: u32 = 0x510c;

pub const NEW_TASK: u32 = 0x5110;
pub const SAVE_TASK: u32 = 0x5111;
/// Toggles completion; the caption changes to "撤销完成" for completed rows.
pub const TOGGLE_COMPLETED: u32 = 0x5112;
pub const SOFT_DELETE: u32 = 0x5113;
pub const TOGGLE_RECYCLE_BIN: u32 = 0x5114;
pub const RESTORE_TASK: u32 = 0x5115;
/// Explicitly discard a draft and reload the newest stored revision.
pub const RELOAD_TASK: u32 = 0x5116;
/// Open the independent recurring-task series window for this view.
pub const RECURRING_TASK: u32 = 0x5117;
/// Open the child checklist of this saved task, independent of its list index.
pub const SUBTASKS: u32 = 0x5118;

pub const ALL: &[u32] = &[
    TASK_LIST,
    TITLE_EDIT,
    NOTES_EDIT,
    DATE_EDIT,
    REMINDER_MINUTES_EDIT,
    STATUS,
    VIEW_HEADING,
    TITLE_LABEL,
    NOTES_LABEL,
    DATE_LABEL,
    REMINDER_LABEL,
    ID_HINT,
    NEW_TASK,
    SAVE_TASK,
    TOGGLE_COMPLETED,
    SOFT_DELETE,
    TOGGLE_RECYCLE_BIN,
    RESTORE_TASK,
    RELOAD_TASK,
    RECURRING_TASK,
    SUBTASKS,
];
