fn main() {
    let args: Vec<_> = std::env::args().skip(1).collect();
    if args.first().is_some_and(|s| s == "--observe") {
        let count = match args
            .get(1)
            .and_then(|s| s.parse::<usize>().ok())
            .filter(|n| (2..=15).contains(n))
        {
            Some(n) if args.len() == 2 => n,
            _ => {
                eprintln!("usage: performance-panel-self-check --observe <2..15 samples>");
                std::process::exit(2);
            }
        };
        if let Err(error) = observe(count) {
            eprintln!("FAIL: {error}");
            std::process::exit(1);
        }
        return;
    }
    if !args.is_empty() {
        eprintln!("unknown performance self-check argument");
        std::process::exit(2);
    }
    if let Err(error) = harbor_performance_panel::self_check() {
        eprintln!("FAIL: {error}");
        std::process::exit(1);
    }
    println!("{{\"self_check\":\"pass\",\"hidden\":true,\"shared_reads\":true,\"hide_minimize_resume_close\":true,\"backend_resources_after_close\":0,\"device_values\":\"run --observe\"}}");
}

#[cfg(windows)]
fn status(value: harbor_performance_panel::MetricStatus) -> String {
    use harbor_performance_panel::MetricStatus::*;
    match value {
        Error { api, code } => format!("{{\"state\":\"error\",\"api\":\"{api}\",\"code\":{code}}}"),
        other => {
            let name = match other {
                Inactive => "inactive",
                WarmingUp => "warming-up",
                Available => "available",
                Unavailable => "unavailable",
                InvalidData => "invalid-data",
                Error { .. } => unreachable!(),
            };
            format!("{{\"state\":\"{name}\"}}")
        }
    }
}

#[cfg(windows)]
fn observe(count: usize) -> Result<(), String> {
    use harbor_performance_panel::{MetricStatus, SharedSampler, WindowsSampler};
    use std::time::{Duration, Instant};
    let hub = SharedSampler::new(WindowsSampler::default(), Duration::from_secs(1));
    let mut client = hub.subscribe();
    let mut mirror = hub.subscribe();
    client.set_active(true);
    mirror.set_active(true);
    let mut gpu_available = 0;
    let mut network_available = 0;
    let started = Instant::now();
    for index in 0..count {
        if index > 0 {
            std::thread::sleep(Duration::from_millis(1050));
        }
        let metrics = client.tick().ok_or("device consumer inactive")?;
        let before = hub.stats().sample_count;
        if mirror.tick() != Some(metrics) || hub.stats().sample_count != before {
            return Err(
                "mirrored device consumer issued an extra read or got a different snapshot".into(),
            );
        }
        if metrics.gpu_status == MetricStatus::Available {
            gpu_available += 1;
        }
        if metrics.network_status == MetricStatus::Available {
            network_available += 1;
        }
        let number = |n: Option<f64>| {
            n.filter(|v| v.is_finite())
                .map_or("null".into(), |v| format!("{v:.6}"))
        };
        let memory = metrics.memory.map_or("null".into(), |m| {
            format!(
                "{{\"used_bytes\":{},\"total_bytes\":{}}}",
                m.used_bytes, m.total_bytes
            )
        });
        println!("{{\"event\":\"device-sample\",\"source\":\"real-win32\",\"index\":{index},\"monotonic_ms\":{},\"cpu_percent\":{},\"cpu_status\":{},\"memory\":{memory},\"memory_status\":{},\"gpu_percent\":{},\"gpu_status\":{},\"engine_instances\":{},\"download_bytes_per_sec\":{},\"upload_bytes_per_sec\":{},\"network_status\":{},\"physical_interfaces\":{},\"shared_source_reads\":{before}}}",
            metrics.monotonic_ms,number(metrics.cpu_percent),status(metrics.cpu_status),status(metrics.memory_status),number(metrics.gpu_percent),status(metrics.gpu_status),metrics.engine_count,
            number(metrics.network.map(|n| n.download_bytes_per_sec)),number(metrics.network.map(|n| n.upload_bytes_per_sec)),status(metrics.network_status),metrics.interface_count);
    }
    client.set_active(false);
    mirror.set_active(false);
    let paused = hub.stats();
    std::thread::sleep(Duration::from_millis(1050));
    if client.tick().is_some()
        || hub.stats() != paused
        || paused.backend_resources != 0
        || paused.active_consumers != 0
    {
        return Err("inactive real hub sampled or retained backend resources".into());
    }
    println!("{{\"event\":\"all-consumers-paused\",\"duration_ms\":1050,\"reads_unchanged\":true,\"backend_resources\":0}}");
    client.set_active(true);
    let resumed = client.tick().ok_or("resume failed")?;
    if resumed.cpu_percent.is_some() || resumed.network.is_some() || resumed.gpu_percent.is_some() {
        return Err("resume retained stale device deltas".into());
    }
    println!("{{\"event\":\"resumed-baseline\",\"cpu_status\":{},\"network_status\":{},\"gpu_status\":{}}}",status(resumed.cpu_status),status(resumed.network_status),status(resumed.gpu_status));
    drop(client);
    drop(mirror);
    let closed = hub.stats();
    if closed.active_consumers != 0 || closed.backend_resources != 0 {
        return Err("device consumers leaked backend resources".into());
    }
    println!("{{\"event\":\"observation-complete\",\"source\":\"real-win32\",\"samples\":{count},\"gpu_available_samples\":{gpu_available},\"network_available_samples\":{network_available},\"backend_resources\":0,\"active_consumers\":0,\"elapsed_ms\":{}}}",started.elapsed().as_millis());
    Ok(())
}

#[cfg(not(windows))]
fn observe(_: usize) -> Result<(), String> {
    Err("device observation requires Windows".into())
}
