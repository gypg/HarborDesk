//! Only offer the real AppBar on the signed-in user's interactive Windows desktop.
//! This probe opens no files, creates no profiles and calls no AppBar API.
use std::{ffi::OsString, os::windows::ffi::OsStringExt, path::PathBuf, ptr::null_mut};
use windows_sys::{
    core::GUID,
    Win32::{
        Foundation::{CloseHandle, HANDLE},
        Security::TOKEN_QUERY,
        System::{Com::CoTaskMemFree, StationsAndDesktops::*, Threading::*},
        UI::Shell::{
            FOLDERID_LocalAppData, FOLDERID_RoamingAppData, GetUserProfileDirectoryW,
            SHGetKnownFolderPath, KF_FLAG_DONT_VERIFY,
        },
    },
};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Route {
    Interactive,
    DesktopReadOnly,
    ProfileReadOnly,
    RequestedReadOnly,
}

impl Route {
    pub fn label(self) -> &'static str {
        match self {
            Self::Interactive => "interactive-profile",
            Self::DesktopReadOnly => "read-only-desktop",
            Self::ProfileReadOnly => "read-only-profile",
            Self::RequestedReadOnly => "read-only-requested",
        }
    }
}

fn user_object_name(handle: HANDLE) -> Option<String> {
    let mut buf = [0u16; 256];
    let mut used = 0;
    if handle == 0
        || unsafe {
            GetUserObjectInformationW(
                handle,
                UOI_NAME,
                buf.as_mut_ptr().cast(),
                (buf.len() * 2) as u32,
                &mut used,
            )
        } == 0
        || used < 2
        || used % 2 != 0
    {
        return None;
    }
    let s = buf.get(..(used / 2) as usize)?.strip_suffix(&[0])?;
    if s.contains(&0) {
        return None;
    }
    String::from_utf16(s).ok()
}

fn accepts_input() -> bool {
    unsafe {
        let input = OpenInputDesktop(0, 0, DESKTOP_READOBJECTS);
        if input == 0 {
            return false;
        }
        let is = |h, s: &str| user_object_name(h).is_some_and(|n| n.eq_ignore_ascii_case(s));
        let ordinary = is(GetProcessWindowStation(), "WinSta0")
            && is(GetThreadDesktop(GetCurrentThreadId()), "Default")
            && is(input, "Default");
        CloseDesktop(input);
        ordinary
    }
}

fn known_folder(id: &GUID, token: HANDLE) -> Option<PathBuf> {
    unsafe {
        let mut p = null_mut();
        let rc = SHGetKnownFolderPath(id, KF_FLAG_DONT_VERIFY as u32, token, &mut p);
        if p.is_null() {
            return None;
        }
        let path = if rc >= 0 {
            (0..32768)
                .find(|&i| *p.add(i) == 0)
                .map(|n| PathBuf::from(OsString::from_wide(std::slice::from_raw_parts(p, n))))
        } else {
            None
        };
        CoTaskMemFree(p.cast());
        path
    }
}

fn system_paths() -> Option<[PathBuf; 3]> {
    let mut token = 0;
    if unsafe { OpenProcessToken(GetCurrentProcess(), TOKEN_QUERY, &mut token) } == 0 {
        return None;
    }
    let result = (|| {
        let mut home = vec![0u16; 32768];
        let mut n = home.len() as u32;
        if unsafe { GetUserProfileDirectoryW(token, home.as_mut_ptr(), &mut n) } == 0 {
            return None;
        }
        let nul = home.iter().position(|&x| x == 0)?;
        Some([
            PathBuf::from(OsString::from_wide(&home[..nul])),
            known_folder(&FOLDERID_LocalAppData, token)?,
            known_folder(&FOLDERID_RoamingAppData, token)?,
        ])
    })();
    unsafe {
        CloseHandle(token);
    }
    result
}

fn matches_profile(system: Option<[PathBuf; 3]>, process: [Option<PathBuf>; 3]) -> bool {
    system.is_some_and(|expected| {
        expected.iter().zip(process).all(|(a, b)| {
            a.is_absolute()
                && b.as_ref()
                    .is_some_and(|b| b.is_absolute() && b.as_os_str() == a.as_os_str())
        })
    })
}

fn choose(forced: bool, desktop: impl FnOnce() -> bool, profile: impl FnOnce() -> bool) -> Route {
    if forced {
        Route::RequestedReadOnly
    } else if !desktop() {
        Route::DesktopReadOnly
    } else if !profile() {
        Route::ProfileReadOnly
    } else {
        Route::Interactive
    }
}

pub fn route() -> Route {
    choose(
        std::env::var_os("HARBORDOCK_TASKBAR_READ_ONLY").is_some(),
        accepts_input,
        || {
            matches_profile(
                system_paths(),
                ["USERPROFILE", "LOCALAPPDATA", "APPDATA"]
                    .map(|k| std::env::var_os(k).map(PathBuf::from)),
            )
        },
    )
}

pub(crate) fn require_interactive() -> Result<(), crate::Error> {
    if route() == Route::Interactive {
        Ok(())
    } else {
        Err(crate::Error::new("context_changed"))
    }
}

#[cfg(test)]
mod context_tests {
    use super::*;

    #[test]
    fn explicit_read_only_never_inspects_the_desktop_or_profile() {
        assert_eq!(
            choose(true, || panic!(), || panic!()),
            Route::RequestedReadOnly
        );
    }
    #[test]
    fn off_input_desktop_never_opens_the_profile() {
        assert_eq!(choose(false, || false, || panic!()), Route::DesktopReadOnly);
    }
    #[test]
    fn only_matching_context_offers_preview() {
        assert_eq!(choose(false, || true, || false), Route::ProfileReadOnly);
        assert_eq!(choose(false, || true, || true), Route::Interactive);
    }
    #[test]
    fn every_single_redirect_missing_or_unknown_path_denies_access() {
        let a = [r"C:\Accounts\Desk", r"E:\Local data", r"F:\Roaming"].map(PathBuf::from);
        let good = a.clone().map(Some);
        assert!(matches_profile(Some(a.clone()), good.clone()));
        assert!(!matches_profile(None, good.clone()));
        for i in 0..3 {
            for bad in [
                None,
                Some(PathBuf::from("relative")),
                Some(PathBuf::from(r"F:\isolated")),
            ] {
                let mut paths = good.clone();
                paths[i] = bad;
                assert!(!matches_profile(Some(a.clone()), paths));
            }
        }
    }
}
