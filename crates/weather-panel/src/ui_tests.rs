use super::*;
use std::{
    fs,
    path::PathBuf,
    time::{SystemTime, UNIX_EPOCH},
};

struct TempStore(PathBuf);
impl Drop for TempStore {
    fn drop(&mut self) {
        let _ = fs::remove_file(Store::at(&self.0).file());
        let _ = fs::remove_dir(&self.0);
    }
}
struct Hidden(HWND);
impl Drop for Hidden {
    fn drop(&mut self) {
        unsafe {
            DestroyWindow(self.0);
        }
        drop_state();
    }
}

#[test]
fn native_confirmation_and_saved_id_survive_denied_location_and_network_failure() {
    crate::inactive::run(|| {
        let tmp = TempStore(
            std::env::temp_dir().join(format!(
                "harbor-weather-ui-{}-{}",
                std::process::id(),
                SystemTime::now()
                    .duration_since(UNIX_EPOCH)
                    .unwrap()
                    .as_nanos()
            )),
        );
        fs::create_dir(&tmp.0).map_err(|e| e.to_string())?;
        let store = Store::at(&tmp.0);
        let mut state = Ui::new(Session::from_store(&store));
        state.store = Some(store.clone());
        let (send, requests) = mpsc::channel();
        state.tx = Some(send); // No transport or location API.
        install_state(state);
        let window = Hidden(build(false)?);
        let h = window.0;
        let places = local_search("朝阳区", 12).places;
        assert!(places.len() >= 2);
        let candidate = places
            .iter()
            .position(|p| p.id != places[0].id && p.name == places[0].name)
            .unwrap();
        populate(h, &places);
        sync_controls(h);
        assert_eq!(text_of(h, ID_CURRENT), "尚未选择地点");
        assert!(!store.file().exists());
        let chosen = &places[candidate];
        unsafe {
            let list = GetDlgItem(h, ID_LIST);
            assert_eq!(SendMessageW(list, LB_GETCURSEL, 0, 0), -1);
            SendMessageW(list, LB_SETCURSEL, candidate, 0);
            SendMessageW(
                h,
                WM_COMMAND,
                ID_LIST as usize | ((LBN_SELCHANGE as usize) << 16),
                list,
            );
            assert!(!store.file().exists());
            SendMessageW(GetDlgItem(h, ID_USE), BM_CLICK, 0, 0);
        }
        let Request::Forecast { ticket, place } = requests.try_recv().unwrap() else {
            panic!("expected forecast after confirmation")
        };
        assert_eq!(&place, chosen);
        assert_eq!(text_of(h, ID_CURRENT), chosen.full_label());
        let saved = fs::read(store.file()).unwrap();
        handle_reply(
            h,
            Reply::Forecast {
                ticket,
                place,
                result: Err(FetchError::Network("offline fixture".into())),
            },
        );
        assert_eq!(snapshot().weather.phase, crate::WeatherPhase::Network);
        apply_system_fix(h, Err("拒绝授权".into()));
        assert_eq!(text_of(h, ID_CURRENT), chosen.full_label());
        assert!(snapshot().note.contains("保留原地点"));
        assert_eq!(saved, fs::read(store.file()).unwrap());
        assert_eq!(Session::from_store(&store).place.as_ref(), Some(chosen));
        assert!(requests.try_recv().is_err());
        Ok(())
    })
    .unwrap();
}
