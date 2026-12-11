#![cfg(windows)]

#[test]
fn media_foundation_silent_wav_integration_check() {
    harbor_music_playback::self_check().unwrap();
}
