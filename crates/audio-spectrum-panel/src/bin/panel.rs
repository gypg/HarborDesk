fn main() {
    let args: Vec<_> = std::env::args().skip(1).collect();
    let result = if args == ["--self-check"] {
        harbor_audio_spectrum_panel::self_check().map(|()| {
            println!("PASS synthetic hidden spectrum panel: explicit start, stop/hide/minimize, device loss and close release");
        })
    } else if args.is_empty() {
        harbor_audio_spectrum_panel::run()
    } else {
        Err("usage: audio-spectrum-panel [--self-check]".into())
    };
    if let Err(error) = result {
        eprintln!("{error}");
        std::process::exit(1);
    }
}
