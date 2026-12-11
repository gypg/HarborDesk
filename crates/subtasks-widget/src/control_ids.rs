//! Stable native control IDs used by Dock automation and accessibility tests.

pub const LIST: u32 = 0x5601;
pub const EDIT: u32 = 0x5602;
pub const NEW_DRAFT: u32 = 0x5603;
pub const SAVE: u32 = 0x5604;
pub const TOGGLE: u32 = 0x5605;
pub const REMOVE: u32 = 0x5606;
pub const STATUS: u32 = 0x5607;
pub const TITLE: u32 = 0x5608;
pub const RELOAD: u32 = 0x5609;
pub const HINT: u32 = 0x560A;

pub const ALL: [u32; 10] = [
    LIST, EDIT, NEW_DRAFT, SAVE, TOGGLE, REMOVE, STATUS, TITLE, RELOAD, HINT,
];
