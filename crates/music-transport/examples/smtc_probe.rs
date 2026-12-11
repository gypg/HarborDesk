use harbor_music_transport::{
    ButtonAvailability, PlaybackStatus, TrackInfo, TransportAction, WakeCallback, WindowsTransport,
};
use std::{
    sync::{
        atomic::{AtomicUsize, Ordering},
        Arc,
    },
    thread,
    time::{Duration, Instant},
};

fn main() {
    if let Err(error) = run() {
        eprintln!("SMTC probe failed: {error}");
        std::process::exit(1);
    }
}

fn run() -> Result<(), Box<dyn std::error::Error>> {
    let seconds = std::env::args()
        .skip_while(|arg| arg != "--seconds")
        .nth(1)
        .map(|value| value.parse::<u64>())
        .transpose()?
        .unwrap_or(30)
        .clamp(1, 600);
    let wakes = Arc::new(AtomicUsize::new(0));
    let callback_wakes = wakes.clone();
    let owner = thread::current();
    let captured = Arc::new(());
    let callback_lifetime = Arc::downgrade(&captured);
    let callback: WakeCallback = Arc::new(move || {
        let _keep_alive = &captured;
        callback_wakes.fetch_add(1, Ordering::SeqCst);
        owner.unpark();
    });
    let mut transport = WindowsTransport::new_with_waker(Some(callback))?;
    transport.set_button_availability(ButtonAvailability {
        play: true,
        pause: true,
        previous: true,
        next: true,
        stop: true,
    })?;
    transport.set_enabled(true)?;
    transport.update_track(
        TrackInfo::new(
            "Harbor SMTC synthetic probe (silent)",
            Some("Offline test metadata".into()),
            Some("No audio source opened".into()),
        )?,
        PlaybackStatus::Paused,
    )?;
    println!("Synthetic metadata published; SMTC status is Paused; no audio source or window was opened.");
    println!("Waiting up to {seconds}s for OS SMTC button events. Ctrl+C exits.");

    let deadline = Instant::now() + Duration::from_secs(seconds);
    while Instant::now() < deadline {
        if let Some(action) = transport.poll_action()? {
            println!("SMTC action: {}", action_name(action));
        }
        thread::park_timeout(Duration::from_millis(50));
    }
    transport.close()?;
    if callback_lifetime.upgrade().is_some() {
        return Err("SMTC close retained its host wake callback".into());
    }
    println!(
        "SMTC handler, wake callback and session closed; observed {} SMTC wake notifications.",
        wakes.load(Ordering::SeqCst)
    );
    Ok(())
}

fn action_name(action: TransportAction) -> &'static str {
    match action {
        TransportAction::Play => "Play",
        TransportAction::Pause => "Pause",
        TransportAction::Previous => "Previous",
        TransportAction::Next => "Next",
        TransportAction::Stop => "Stop",
    }
}
