//! Stable IDs for real Win32 controls and cross-process automation.

pub const ID_PHASE: u32 = 4201;
pub const ID_ROUND: u32 = 4202;
pub const ID_COMPLETED: u32 = 4203;
pub const ID_REMAINING: u32 = 4204;
pub const ID_FOCUS_MINUTES: u32 = 4205;
pub const ID_SHORT_BREAK_MINUTES: u32 = 4206;
pub const ID_LONG_BREAK_MINUTES: u32 = 4207;
pub const ID_ROUNDS: u32 = 4208;
pub const ID_AUTO_START: u32 = 4209;
pub const ID_START_PAUSE: u32 = 4210;
pub const ID_SKIP: u32 = 4211;
pub const ID_RESET_CURRENT: u32 = 4212;
pub const ID_RESET_ALL: u32 = 4213;
pub const ID_NOTICE: u32 = 4214;
pub const ID_LABEL_FOCUS: u32 = 4215;
pub const ID_LABEL_SHORT_BREAK: u32 = 4216;
pub const ID_LABEL_LONG_BREAK: u32 = 4217;
pub const ID_LABEL_ROUNDS: u32 = 4218;
pub const ID_KEY_HINT: u32 = 4219;

pub const ALL: [u32; 19] = [
    ID_PHASE,
    ID_ROUND,
    ID_COMPLETED,
    ID_REMAINING,
    ID_FOCUS_MINUTES,
    ID_SHORT_BREAK_MINUTES,
    ID_LONG_BREAK_MINUTES,
    ID_ROUNDS,
    ID_AUTO_START,
    ID_START_PAUSE,
    ID_SKIP,
    ID_RESET_CURRENT,
    ID_RESET_ALL,
    ID_NOTICE,
    ID_LABEL_FOCUS,
    ID_LABEL_SHORT_BREAK,
    ID_LABEL_LONG_BREAK,
    ID_LABEL_ROUNDS,
    ID_KEY_HINT,
];
