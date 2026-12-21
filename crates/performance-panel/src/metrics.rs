//! Device-independent GPU aggregation and monotonic network deltas.
use std::collections::BTreeMap;

type CounterApi = &'static str;

#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
#[cfg_attr(windows, derive(serde::Serialize, serde::Deserialize))]
pub enum MetricStatus {
    #[default]
    Inactive,
    WarmingUp,
    Available,
    Unavailable,
    InvalidData,
    Error {
        #[cfg_attr(windows, serde(deserialize_with = "crate::session::api_name"))]
        api: CounterApi,
        code: u32,
    },
}

impl MetricStatus {
    pub fn text(self) -> String {
        match self {
            Self::Inactive => "采样暂停".into(),
            Self::WarmingUp => "正在建立基线".into(),
            Self::Available => "实时".into(),
            Self::Unavailable => "不可用 · 无有效设备计数器".into(),
            Self::InvalidData => "不可用 · 计数器数据无效".into(),
            Self::Error { api, code } => format!("不可用 · {api} 错误 0x{code:08X}"),
        }
    }
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct NetworkCounters {
    /// Stable Windows interface LUID, not an array position or display name.
    pub id: u64,
    pub received: u64,
    pub sent: u64,
}

#[derive(Clone, Copy, Debug, Default, PartialEq)]
#[cfg_attr(windows, derive(serde::Serialize, serde::Deserialize))]
pub struct NetworkRates {
    pub download_bytes_per_sec: f64,
    pub upload_bytes_per_sec: f64,
    pub compared_interfaces: usize,
}

#[derive(Clone, Debug, PartialEq)]
pub struct GpuEngine {
    pub name: String,
    pub percent: f64,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq, Ord, PartialOrd)]
struct EngineId(u64, u64, u32, u32);

fn engine_id(name: &str) -> Option<(u32, EngineId)> {
    if name.len() > 1024 {
        return None;
    }
    let name = match name.rsplit_once('#') {
        Some((name, suffix))
            if !suffix.is_empty() && suffix.bytes().all(|b| b.is_ascii_digit()) =>
        {
            name
        }
        Some(_) => return None,
        None => name,
    };
    let (pid, rest) = name.strip_prefix("pid_")?.split_once("_luid_")?;
    if pid.is_empty() || !pid.bytes().all(|b| b.is_ascii_digit()) {
        return None;
    }
    let pid = pid.parse().ok()?;
    let (luid, rest) = rest.split_once("_phys_")?;
    let (high, low) = luid.split_once('_')?;
    let hex = |v: &str| {
        let v = v.strip_prefix("0x").or_else(|| v.strip_prefix("0X"))?;
        if v.is_empty() || v.len() > 8 {
            return None;
        }
        u64::from_str_radix(v, 16).ok()
    };
    let (physical, rest) = rest.split_once("_eng_")?;
    let (engine, kind) = rest.split_once("_engtype_")?;
    if kind.is_empty() || !kind.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'_') {
        return None;
    }
    let decimal = |v: &str| {
        if v.is_empty() || !v.bytes().all(|b| b.is_ascii_digit()) {
            return None;
        }
        v.parse::<u32>().ok()
    };
    Some((
        pid,
        EngineId(hex(high)?, hex(low)?, decimal(physical)?, decimal(engine)?),
    ))
}

/// Sum process instances on each physical engine, then take the busiest engine.
/// Duplicate PDH suffix instances for the same PID/engine are counted once.
/// An absent/invalid array is unavailable; a valid measured zero remains zero.
pub fn gpu_usage(engines: &[GpuEngine]) -> Option<f64> {
    let mut processes = BTreeMap::<(u32, EngineId), f64>::new();
    for item in engines {
        if !item.percent.is_finite() || item.percent < 0.0 {
            continue;
        }
        let Some(id) = engine_id(&item.name) else {
            continue;
        };
        let value = processes.entry(id).or_default();
        *value = value.max(item.percent.min(100.0));
    }
    let mut totals = BTreeMap::<EngineId, f64>::new();
    for ((_, id), value) in processes {
        let sum = totals.entry(id).or_default();
        *sum = (*sum + value).min(100.0);
    }
    totals.values().copied().reduce(f64::max)
}

pub(crate) fn network_rates(
    current: &[NetworkCounters],
    previous: &[NetworkCounters],
    elapsed_ms: u64,
) -> (Option<NetworkRates>, MetricStatus) {
    if current.is_empty() {
        return (None, MetricStatus::Unavailable);
    }
    if elapsed_ms == 0 {
        return (None, MetricStatus::InvalidData);
    }
    fn unique(rows: &[NetworkCounters]) -> Option<BTreeMap<u64, &NetworkCounters>> {
        let map: BTreeMap<_, _> = rows.iter().map(|r| (r.id, r)).collect();
        (map.len() == rows.len()).then_some(map)
    }
    let (Some(now), Some(old)) = (unique(current), unique(previous)) else {
        return (None, MetricStatus::InvalidData);
    };
    let mut rates = NetworkRates::default();
    for (id, row) in now {
        let Some(before) = old.get(&id) else {
            continue;
        };
        let (Some(received), Some(sent)) = (
            row.received.checked_sub(before.received),
            row.sent.checked_sub(before.sent),
        ) else {
            continue;
        };
        rates.download_bytes_per_sec += received as f64 * 1000.0 / elapsed_ms as f64;
        rates.upload_bytes_per_sec += sent as f64 * 1000.0 / elapsed_ms as f64;
        rates.compared_interfaces += 1;
    }
    if rates.compared_interfaces == 0 {
        (None, MetricStatus::WarmingUp)
    } else {
        (Some(rates), MetricStatus::Available)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    fn engine(pid: u32, adapter: u32, id: u32, percent: f64) -> GpuEngine {
        GpuEngine {
            name: format!("pid_{pid}_luid_0x0_0x{adapter:x}_phys_0_eng_{id}_engtype_3D"),
            percent,
        }
    }
    #[test]
    fn gpu_sums_processes_not_distinct_engines_or_adapters() {
        assert_eq!(
            gpu_usage(&[
                engine(1, 1, 0, 30.0),
                engine(2, 1, 0, 35.0),
                engine(1, 1, 1, 50.0),
                engine(1, 2, 0, 40.0)
            ]),
            Some(65.0)
        );
        assert_eq!(
            gpu_usage(&[engine(1, 1, 0, 70.0), engine(2, 1, 0, 80.0)]),
            Some(100.0)
        );
    }
    #[test]
    fn gpu_duplicates_bad_instances_and_unavailable_are_not_fake_idle() {
        let a = engine(1, 1, 0, 12.0);
        let mut duplicate = a.clone();
        duplicate.name.push_str("#1");
        assert_eq!(gpu_usage(&[a, duplicate]), Some(12.0));
        assert_eq!(gpu_usage(&[]), None);
        assert_eq!(
            gpu_usage(&[
                engine(1, 1, 0, f64::NAN),
                engine(2, 1, 0, -1.0),
                GpuEngine {
                    name: "bad".into(),
                    percent: 50.0
                }
            ]),
            None
        );
        assert_eq!(gpu_usage(&[engine(1, 1, 0, 0.0)]), Some(0.0));
        assert!(engine_id("pid_1_luid_0x0_0x1_phys_0_eng_0_engtype_3D#bad").is_none());
    }
    fn row(id: u64, received: u64, sent: u64) -> NetworkCounters {
        NetworkCounters { id, received, sent }
    }
    #[test]
    fn network_matches_luids_ignores_new_interfaces_and_uses_actual_elapsed() {
        let (rates, status) = network_rates(
            &[row(2, 5000, 800), row(1, 3000, 600), row(3, 999999, 999999)],
            &[row(1, 1000, 200), row(2, 1000, 400)],
            2000,
        );
        let rates = rates.unwrap();
        assert_eq!(status, MetricStatus::Available);
        assert_eq!(rates.download_bytes_per_sec, 3000.0);
        assert_eq!(rates.upload_bytes_per_sec, 400.0);
        assert_eq!(rates.compared_interfaces, 2);
    }
    #[test]
    fn network_reset_hotplug_zero_time_and_real_idle_are_distinct() {
        assert_eq!(network_rates(&[], &[], 1000).1, MetricStatus::Unavailable);
        assert_eq!(
            network_rates(&[row(1, 10, 10)], &[row(1, 10, 10)], 0).1,
            MetricStatus::InvalidData
        );
        assert_eq!(
            network_rates(&[row(1, 1, 20)], &[row(1, 10, 10)], 1000).1,
            MetricStatus::WarmingUp
        );
        assert_eq!(
            network_rates(&[row(2, 10, 10)], &[row(1, 10, 10)], 1000).1,
            MetricStatus::WarmingUp
        );
        assert_eq!(
            network_rates(&[row(1, 10, 10)], &[row(1, 10, 10)], 1000)
                .0
                .unwrap()
                .download_bytes_per_sec,
            0.0
        );
        assert_eq!(
            network_rates(&[row(1, 10, 10), row(1, 11, 11)], &[], 1000).1,
            MetricStatus::InvalidData
        );
    }
    #[test]
    fn error_status_retains_api_and_real_code() {
        let text = MetricStatus::Error {
            api: "PdhCollectQueryData",
            code: 0xC0000BB8,
        }
        .text();
        assert!(text.contains("PdhCollectQueryData") && text.contains("C0000BB8"));
    }
}
