use serde::{Deserialize, Serialize};
use std::fmt;

pub const MAX_WIRE_BYTES: usize = 4096;
const MAX_MEDIA_MS: u64 = 7 * 24 * 60 * 60 * 1000;

#[derive(Clone, Copy, Debug, Eq, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum MusicState {
    Idle,
    Loading,
    Ready,
    Playing,
    Paused,
    Stopped,
    Ended,
    Failed,
    Closed,
}

/// Values are sampled from the actual local player by its owner, never from
/// disk timestamps. `position_ms` is a sample, not an extrapolating clock.
#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct MusicSnapshot {
    pub version: u32,
    pub generation: u64,
    pub state: MusicState,
    pub title: Option<String>,
    pub position_ms: Option<u64>,
    pub duration_ms: Option<u64>,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum SourceIssue {
    Disconnected,
    Corrupt,
    FutureVersion,
    Busy,
    WrongProfile,
    WrongProcess,
    Unavailable,
    Reordered,
}

impl fmt::Display for SourceIssue {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(match self {
            Self::Disconnected => "活动源已退出",
            Self::Corrupt => "活动状态损坏或字段无效",
            Self::FutureVersion => "活动状态来自较新版本",
            Self::Busy => "活动状态正在更新",
            Self::WrongProfile => "活动源与当前 profile 不匹配",
            Self::WrongProcess => "活动源进程身份不匹配",
            Self::Unavailable => "活动源无法读取",
            Self::Reordered => "活动状态顺序无效",
        })
    }
}

impl std::error::Error for SourceIssue {}

impl MusicSnapshot {
    pub fn idle() -> Self {
        Self {
            version: 1,
            generation: 0,
            state: MusicState::Idle,
            title: None,
            position_ms: None,
            duration_ms: None,
        }
    }

    pub fn validate(&self) -> Result<(), SourceIssue> {
        if self.version > 1 {
            return Err(SourceIssue::FutureVersion);
        }
        if self.version != 1 {
            return Err(SourceIssue::Corrupt);
        }
        if matches!(self.state, MusicState::Idle | MusicState::Closed) {
            if self.title.is_some() || self.position_ms.is_some() || self.duration_ms.is_some() {
                return Err(SourceIssue::Corrupt);
            }
        } else if self.generation == 0
            || self.title.as_ref().is_none_or(|s| {
                s.trim().is_empty() || s.chars().count() > 512 || s.chars().any(char::is_control)
            })
        {
            return Err(SourceIssue::Corrupt);
        }
        if self.position_ms.is_some_and(|v| v > MAX_MEDIA_MS)
            || self.duration_ms.is_some_and(|v| v == 0 || v > MAX_MEDIA_MS)
            || self
                .position_ms
                .zip(self.duration_ms)
                .is_some_and(|(p, d)| p > d)
        {
            return Err(SourceIssue::Corrupt);
        }
        Ok(())
    }

    pub fn decode(bytes: &[u8]) -> Result<Self, SourceIssue> {
        if bytes.is_empty() || bytes.len() > MAX_WIRE_BYTES {
            return Err(SourceIssue::Corrupt);
        }
        // Check the envelope before strict decoding, so a future schema's
        // unknown fields still get the useful future-version category.
        let v: serde_json::Value =
            serde_json::from_slice(bytes).map_err(|_| SourceIssue::Corrupt)?;
        if v.get("version")
            .and_then(|n| n.as_u64())
            .is_some_and(|n| n > 1)
        {
            return Err(SourceIssue::FutureVersion);
        }
        let result: Self = serde_json::from_slice(bytes).map_err(|_| SourceIssue::Corrupt)?;
        result.validate()?;
        Ok(result)
    }
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub enum Observation {
    Unbound,
    Live(MusicSnapshot),
    Issue(SourceIssue),
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct View {
    pub active: bool,
    pub status: String,
    pub title: String,
    pub details: String,
}

impl View {
    pub fn from_observation(observation: &Observation) -> Self {
        match observation {
            Observation::Unbound => Self {
                active: false,
                status: "空闲".into(), title: "暂无活动".into(),
                details: "暂无音乐或待办提醒".into(),
            },
            Observation::Issue(issue) => Self {
                active: true,
                status: format!("状态不可用 · {issue}"), title: "本地音乐".into(),
                details: issue.to_string(),
            },
            Observation::Live(snapshot) => {
                let state = match snapshot.state {
                    MusicState::Idle => "空闲", MusicState::Loading => "正在加载", MusicState::Ready => "曲目已就绪",
                    MusicState::Playing => "正在播放", MusicState::Paused => "已暂停", MusicState::Stopped => "已停止",
                    MusicState::Ended => "播放结束", MusicState::Failed => "播放失败", MusicState::Closed => "空闲 · 活动源已关闭",
                };
                let title = snapshot.title.clone().unwrap_or_else(|| "暂无活动".into());
                let position = snapshot.position_ms.map(clock).unwrap_or_else(|| "尚未提供".into());
                let duration = snapshot.duration_ms.map(clock).unwrap_or_else(|| "未知".into());
                let details = if snapshot.title.is_some() {
                    format!("实测进度   {position} / {duration}")
                } else {
                    "暂无音乐或待办提醒".into()
                };
                Self { active: snapshot.title.is_some(), status: format!("本地音乐 · {state}"), title, details }
            }
        }
    }
}

fn clock(ms: u64) -> String {
    format!("{}:{:02}", ms / 60_000, (ms / 1000) % 60)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn playing() -> MusicSnapshot {
        MusicSnapshot {
            version: 1,
            generation: 1,
            state: MusicState::Playing,
            title: Some("测试 · 音乐".into()),
            position_ms: Some(1250),
            duration_ms: Some(2500),
        }
    }

    #[test]
    fn every_lifecycle_has_distinct_chinese_state() {
        let mut snapshot = playing();
        let mut texts = std::collections::HashSet::new();
        for state in [
            MusicState::Loading,
            MusicState::Ready,
            MusicState::Playing,
            MusicState::Paused,
            MusicState::Stopped,
            MusicState::Ended,
            MusicState::Failed,
        ] {
            snapshot.state = state;
            assert!(
                texts.insert(View::from_observation(&Observation::Live(snapshot.clone())).status)
            );
        }
        assert!(View::from_observation(&Observation::Unbound)
            .status
            .contains("空闲"));
    }

    #[test]
    fn malformed_future_unknown_and_inconsistent_records_are_rejected() {
        for bytes in [b"{bad".as_slice(), b"null", b"{}", b"[]", b"\xff"] {
            assert_eq!(MusicSnapshot::decode(bytes), Err(SourceIssue::Corrupt));
        }
        let bytes = serde_json::to_vec(&playing()).unwrap();
        assert_eq!(MusicSnapshot::decode(&bytes).unwrap(), playing());
        let mut value: serde_json::Value = serde_json::from_slice(&bytes).unwrap();
        value["extra"] = true.into();
        assert_eq!(
            MusicSnapshot::decode(&serde_json::to_vec(&value).unwrap()),
            Err(SourceIssue::Corrupt)
        );
        value["version"] = 99.into();
        assert_eq!(
            MusicSnapshot::decode(&serde_json::to_vec(&value).unwrap()),
            Err(SourceIssue::FutureVersion)
        );
        let mut bad = playing();
        bad.position_ms = Some(3000);
        assert_eq!(bad.validate(), Err(SourceIssue::Corrupt));
        bad = playing();
        bad.title = Some("bad\ntext".into());
        assert_eq!(bad.validate(), Err(SourceIssue::Corrupt));
        bad = playing();
        bad.generation = 0;
        assert_eq!(bad.validate(), Err(SourceIssue::Corrupt));
        bad = MusicSnapshot::idle();
        bad.title = Some("stale".into());
        assert_eq!(bad.validate(), Err(SourceIssue::Corrupt));
    }

    #[test]
    fn elapsed_wall_time_never_turns_a_saved_sample_into_a_live_clock() {
        let observation = Observation::Live(playing());
        let before = View::from_observation(&observation);
        let after = View::from_observation(&observation);
        assert_eq!(before, after);
        assert!(before.details.contains("0:01 / 0:02"));
        assert!(before.details.contains("实测"));
    }
}
