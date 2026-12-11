//! Stable Win32 child IDs for external native QA.

pub const ID_TITLE: u32 = 5701;
pub const ID_DATE_LABEL: u32 = 5702;
pub const ID_DATE_EDIT: u32 = 5703;
pub const ID_QUERY: u32 = 5704;
pub const ID_SOURCE_LABEL: u32 = 5705;
pub const ID_SOURCE: u32 = 5706;
pub const ID_FREQUENCY_LABEL: u32 = 5707;
pub const ID_FREQUENCY: u32 = 5708;
pub const ID_INTERVAL_LABEL: u32 = 5709;
pub const ID_INTERVAL: u32 = 5710;
pub const ID_END_LABEL: u32 = 5711;
pub const ID_END_EDIT: u32 = 5712;
pub const ID_STATUS: u32 = 5713;
pub const ID_SAVE: u32 = 5714;
pub const ID_CANCEL: u32 = 5715;
pub const ID_PROJECTION_LABEL: u32 = 5716;
pub const ID_PROJECTION: u32 = 5717;
pub const ID_DONE: u32 = 5718;
pub const ID_SKIP: u32 = 5719;
pub const ID_CLEAR_EXCEPTION: u32 = 5720;
pub const ID_NOTICE: u32 = 5721;
pub const ID_HINT: u32 = 5722;
/// Added after the external contract: stops the saved sidecar rule while
/// retaining the v1 source task. It is deliberately outside IDs 5701–5722.
pub const ID_REMOVE_RULE: u32 = 5723;

pub const ALL: [u32; 23] = [
    ID_TITLE,
    ID_DATE_LABEL,
    ID_DATE_EDIT,
    ID_QUERY,
    ID_SOURCE_LABEL,
    ID_SOURCE,
    ID_FREQUENCY_LABEL,
    ID_FREQUENCY,
    ID_INTERVAL_LABEL,
    ID_INTERVAL,
    ID_END_LABEL,
    ID_END_EDIT,
    ID_STATUS,
    ID_SAVE,
    ID_CANCEL,
    ID_PROJECTION_LABEL,
    ID_PROJECTION,
    ID_DONE,
    ID_SKIP,
    ID_CLEAR_EXCEPTION,
    ID_NOTICE,
    ID_HINT,
    ID_REMOVE_RULE,
];
