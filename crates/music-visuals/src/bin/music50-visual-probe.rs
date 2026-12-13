use std::{
    path::PathBuf,
    time::{Duration, Instant},
};
fn main() {
    let a = std::env::args().skip(1).collect::<Vec<_>>();
    let result = (|| -> Result<(), String> {
        if a.len() != 3 {
            return Err("config profile report required".into());
        }
        let config: harbor_music_visuals::Config =
            serde_json::from_slice(&std::fs::read(&a[0]).map_err(|e| e.to_string())?)
                .map_err(|e| e.to_string())?;
        let mut runtime = harbor_music_visuals::Runtime::start(&config, &PathBuf::from(&a[1]))?;
        let doc = harbor_music_lyrics::timed::Document::parse(
            harbor_music_lyrics::timed::Format::Yrc,
            b"[0,10000](0,5000,0)Owned (5000,5000,0)visual",
        )
        .map_err(|e| e.to_string())?;
        let start = Instant::now();
        let mut good = false;
        while start.elapsed() < Duration::from_secs(15) {
            let analysis = runtime.audio_analysis();
            if analysis["bins"].as_array().map(|v| v.len()) != Some(32)
                || analysis["eq24"].as_array().map(|v| v.len()) != Some(24)
            {
                return Err("audio analysis contract shape".into());
            }
            runtime.publish(harbor_music_visuals::lyric_state(
                Some(&doc),
                start.elapsed().as_millis() as u64,
                true,
                true,
                "Owned visual",
                analysis,
            ))?;
            let e = runtime.evidence();
            let frames = e["events"]
                .as_array()
                .map(|rows| {
                    rows.iter().any(|v| {
                        if config.mode == "mineradio" {
                            v["renderedFrames"].as_u64().unwrap_or(0) > 3
                        } else {
                            v["referenceRenders"].as_u64().unwrap_or(0) > 0
                                && v["referenceState"] == "ready"
                                && (v["stageCanvases"].as_u64().unwrap_or(0) > 0
                                    || v["stageText"].as_str().unwrap_or("").contains("Owned"))
                        }
                    })
                })
                .unwrap_or(false);
            if frames {
                good = true;
                break;
            }
            std::thread::sleep(Duration::from_millis(80));
        }
        runtime.publish(harbor_music_visuals::lyric_state(
            Some(&doc),
            2000,
            false,
            false,
            "Owned visual",
            runtime.audio_analysis(),
        ))?;
        std::thread::sleep(Duration::from_millis(180));
        let receipt = runtime.shutdown();
        std::fs::write(&a[2], serde_json::to_vec_pretty(&receipt).unwrap())
            .map_err(|e| e.to_string())?;
        if !good {
            return Err("no actual rendered frames; inspect report".into());
        }
        let folia_disposed = receipt["renderer"]["events"]
            .as_array()
            .and_then(|events| events.iter().find(|event| event["event"] == "disposed"))
            .map(|event| event["foliaDisposed"].as_bool().unwrap_or(false))
            .unwrap_or(config.mode == "mineradio");
        if receipt["renderer"]["disposed"] != true
            || receipt["process"]["job_active_processes"] != 0
            || receipt["process"]["natural"] != true
            || receipt["process"]["exit_code"] != 0
            || receipt["audio_shutdown"]["joined"] != true
            || !folia_disposed
        {
            return Err("visual/audio cleanup failed".into());
        }
        Ok(())
    })();
    if let Err(e) = result {
        eprintln!("{e}");
        std::process::exit(1);
    }
}
