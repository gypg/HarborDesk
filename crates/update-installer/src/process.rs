use crate::*;
use serde::{Deserialize, Serialize};
use std::{
    mem::{size_of, zeroed},
    os::windows::{ffi::OsStrExt, process::CommandExt},
    ptr::{null, null_mut},
    time::{Duration, Instant},
};
use windows_sys::Win32::{
    Foundation::*,
    System::{JobObjects::*, Threading::*},
};

struct Handle(HANDLE);
impl Drop for Handle {
    fn drop(&mut self) {
        if self.0 != 0 && self.0 != INVALID_HANDLE_VALUE {
            unsafe {
                CloseHandle(self.0);
            }
        }
    }
}
fn wide(value: &std::ffi::OsStr) -> Vec<u16> {
    value.encode_wide().chain([0]).collect()
}
fn image(handle: HANDLE) -> Result<PathBuf, String> {
    let mut buffer = vec![0u16; 32768];
    let mut len = buffer.len() as u32;
    if unsafe { QueryFullProcessImageNameW(handle, 0, buffer.as_mut_ptr(), &mut len) } == 0 {
        return Err(std::io::Error::last_os_error().to_string());
    }
    Ok(PathBuf::from(std::ffi::OsString::from_wide(
        &buffer[..len as usize],
    )))
}
use std::os::windows::ffi::OsStringExt;
fn created(handle: HANDLE) -> Result<u64, String> {
    let (mut c, mut e, mut k, mut u): (FILETIME, FILETIME, FILETIME, FILETIME) =
        unsafe { zeroed() };
    if unsafe { GetProcessTimes(handle, &mut c, &mut e, &mut k, &mut u) } == 0 {
        return Err(std::io::Error::last_os_error().to_string());
    }
    Ok((u64::from(c.dwHighDateTime) << 32) | u64::from(c.dwLowDateTime))
}
#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ParentIdentity {
    pub pid: u32,
    pub created: u64,
    pub image: PathBuf,
}
impl ParentIdentity {
    pub fn current() -> Result<Self, String> {
        let h = unsafe { GetCurrentProcess() };
        Ok(Self {
            pid: std::process::id(),
            created: created(h)?,
            image: image(h)?.canonicalize().map_err(|e| e.to_string())?,
        })
    }
}
pub fn wait_parent(parent: &ParentIdentity, timeout: Duration) -> Result<(), String> {
    VerifiedParent::open(parent)?.wait(timeout)
}
pub struct VerifiedParent(Handle);
impl VerifiedParent {
    pub fn open(parent: &ParentIdentity) -> Result<Self, String> {
        if parent.pid == std::process::id() {
            return Err("helper cannot wait for itself".into());
        }
        let process = Handle(unsafe {
            OpenProcess(
                PROCESS_QUERY_LIMITED_INFORMATION | PROCESS_SYNCHRONIZE,
                0,
                parent.pid,
            )
        });
        if process.0 == 0 {
            return Err(format!(
                "parent identity no longer verifiable: {}",
                std::io::Error::last_os_error()
            ));
        }
        if created(process.0)? != parent.created
            || image(process.0)?
                .canonicalize()
                .map_err(|e| e.to_string())?
                != parent.image
        {
            return Err("parent PID/creation/image identity mismatch".into());
        }
        Ok(Self(process))
    }
    pub fn wait(&self, timeout: Duration) -> Result<(), String> {
        let status = unsafe {
            WaitForSingleObject(
                self.0 .0,
                timeout.as_millis().min(u128::from(u32::MAX - 1)) as u32,
            )
        };
        if status != WAIT_OBJECT_0 {
            return Err(format!(
                "parent did not exit within bounded wait ({status})"
            ));
        }
        Ok(())
    }
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct ProbeReceipt {
    pub requested: PathBuf,
    pub actual_image: PathBuf,
    pub sha256: String,
    pub version: String,
    pub exit_code: u32,
    pub natural_exit: bool,
    pub job_active_before_close: u32,
}
fn active(job: HANDLE) -> Result<u32, String> {
    let mut info: JOBOBJECT_BASIC_ACCOUNTING_INFORMATION = unsafe { zeroed() };
    if unsafe {
        QueryInformationJobObject(
            job,
            JobObjectBasicAccountingInformation,
            (&mut info as *mut JOBOBJECT_BASIC_ACCOUNTING_INFORMATION).cast(),
            size_of::<JOBOBJECT_BASIC_ACCOUNTING_INFORMATION>() as u32,
            null_mut(),
        )
    } == 0
    {
        return Err(std::io::Error::last_os_error().to_string());
    }
    Ok(info.ActiveProcesses)
}
/// Executes only the already verified payload with --version. The process is
/// created suspended, assigned to its own Job, identity checked, then resumed.
/// Output is a bounded file, never an inheritable pipe that can block EOF.
pub fn probe(exe: &Path, version: &str, timeout: Duration) -> Result<ProbeReceipt, String> {
    package::verify_pe(exe)?;
    let guard = regular_read(exe)?;
    let expected = exe.canonicalize().map_err(|e| e.to_string())?;
    let sha256 = hash_file(exe)?;
    let output = exe
        .parent()
        .ok_or("missing probe directory")?
        .join(format!(".harbor-probe-{}.log", nonce()));
    let result = (|| {
        use windows_sys::Win32::Storage::FileSystem::*;
        let mut security = windows_sys::Win32::Security::SECURITY_ATTRIBUTES {
            nLength: size_of::<windows_sys::Win32::Security::SECURITY_ATTRIBUTES>() as u32,
            lpSecurityDescriptor: null_mut(),
            bInheritHandle: 1,
        };
        let out = Handle(unsafe {
            CreateFileW(
                wide(output.as_os_str()).as_ptr(),
                GENERIC_WRITE,
                FILE_SHARE_READ,
                &mut security,
                CREATE_NEW,
                FILE_ATTRIBUTE_NORMAL,
                0,
            )
        });
        if out.0 == INVALID_HANDLE_VALUE {
            return Err(std::io::Error::last_os_error().to_string());
        }
        let input = Handle(unsafe {
            CreateFileW(
                wide(std::ffi::OsStr::new("NUL")).as_ptr(),
                GENERIC_READ,
                FILE_SHARE_READ | FILE_SHARE_WRITE,
                &mut security,
                OPEN_EXISTING,
                FILE_ATTRIBUTE_NORMAL,
                0,
            )
        });
        if input.0 == INVALID_HANDLE_VALUE {
            return Err(std::io::Error::last_os_error().to_string());
        }
        let job = Handle(unsafe { CreateJobObjectW(null(), null()) });
        if job.0 == 0 {
            return Err(std::io::Error::last_os_error().to_string());
        }
        let mut limits: JOBOBJECT_EXTENDED_LIMIT_INFORMATION = unsafe { zeroed() };
        limits.BasicLimitInformation.LimitFlags = JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE;
        if unsafe {
            SetInformationJobObject(
                job.0,
                JobObjectExtendedLimitInformation,
                (&limits as *const JOBOBJECT_EXTENDED_LIMIT_INFORMATION).cast(),
                size_of::<JOBOBJECT_EXTENDED_LIMIT_INFORMATION>() as u32,
            )
        } == 0
        {
            return Err(std::io::Error::last_os_error().to_string());
        }
        let mut bytes = 0usize;
        unsafe {
            InitializeProcThreadAttributeList(null_mut(), 1, 0, &mut bytes);
        }
        let mut attributes = vec![0usize; bytes.div_ceil(size_of::<usize>())];
        let list = attributes.as_mut_ptr().cast();
        if unsafe { InitializeProcThreadAttributeList(list, 1, 0, &mut bytes) } == 0 {
            return Err(std::io::Error::last_os_error().to_string());
        }
        struct Attributes(LPPROC_THREAD_ATTRIBUTE_LIST);
        impl Drop for Attributes {
            fn drop(&mut self) {
                unsafe { DeleteProcThreadAttributeList(self.0) }
            }
        }
        let _attributes = Attributes(list);
        let mut handles = [out.0, input.0];
        if unsafe {
            UpdateProcThreadAttribute(
                list,
                0,
                PROC_THREAD_ATTRIBUTE_HANDLE_LIST as usize,
                handles.as_mut_ptr().cast(),
                size_of_val(&handles),
                null_mut(),
                null(),
            )
        } == 0
        {
            return Err(std::io::Error::last_os_error().to_string());
        }
        let mut startup: STARTUPINFOEXW = unsafe { zeroed() };
        startup.StartupInfo.cb = size_of::<STARTUPINFOEXW>() as u32;
        startup.StartupInfo.dwFlags = STARTF_USESTDHANDLES;
        startup.StartupInfo.hStdOutput = out.0;
        startup.StartupInfo.hStdError = out.0;
        startup.StartupInfo.hStdInput = input.0;
        startup.lpAttributeList = list;
        let mut process: PROCESS_INFORMATION = unsafe { zeroed() };
        let mut command = wide(std::ffi::OsStr::new(&format!(
            "\"{}\" --version",
            expected.display()
        )));
        if unsafe {
            CreateProcessW(
                wide(expected.as_os_str()).as_ptr(),
                command.as_mut_ptr(),
                null(),
                null(),
                1,
                CREATE_SUSPENDED | CREATE_NO_WINDOW | EXTENDED_STARTUPINFO_PRESENT,
                null(),
                wide(exe.parent().unwrap().as_os_str()).as_ptr(),
                &startup.StartupInfo,
                &mut process,
            )
        } == 0
        {
            return Err(std::io::Error::last_os_error().to_string());
        }
        let child = Handle(process.hProcess);
        let thread = Handle(process.hThread);
        let run = (|| {
            if unsafe { AssignProcessToJobObject(job.0, child.0) } == 0 {
                return Err(std::io::Error::last_os_error().to_string());
            }
            let actual = image(child.0)?.canonicalize().map_err(|e| e.to_string())?;
            if actual != expected {
                return Err("probe image path mismatch".into());
            }
            if unsafe { ResumeThread(thread.0) } == u32::MAX {
                return Err(std::io::Error::last_os_error().to_string());
            }
            let status = unsafe {
                WaitForSingleObject(
                    child.0,
                    timeout.as_millis().min(u128::from(u32::MAX - 1)) as u32,
                )
            };
            if status != WAIT_OBJECT_0 {
                return Err("version probe exceeded bounded deadline".into());
            }
            let mut exit = 0;
            if unsafe { GetExitCodeProcess(child.0, &mut exit) } == 0 {
                return Err(std::io::Error::last_os_error().to_string());
            }
            let until = Instant::now() + Duration::from_secs(2);
            let mut count = active(job.0)?;
            while count != 0 && Instant::now() < until {
                std::thread::sleep(Duration::from_millis(10));
                count = active(job.0)?;
            }
            if count != 0 {
                return Err(format!(
                    "version probe requires forced descendant cleanup: {count}"
                ));
            }
            drop(out);
            let metadata = fs::metadata(&output).map_err(|e| e.to_string())?;
            if metadata.len() > 65536 {
                return Err("version output exceeds 64 KiB".into());
            }
            let text = fs::read_to_string(&output).map_err(|e| e.to_string())?;
            if exit != 0 || text.trim() != format!("HarborDesk Dock {version}") {
                return Err(format!(
                    "version probe mismatch (exit={exit}): {}",
                    text.trim()
                ));
            }
            Ok(ProbeReceipt {
                requested: expected.clone(),
                actual_image: actual,
                sha256,
                version: version.into(),
                exit_code: exit,
                natural_exit: true,
                job_active_before_close: count,
            })
        })();
        if run.is_err() {
            unsafe {
                TerminateProcess(child.0, 1);
                TerminateJobObject(job.0, 1);
                WaitForSingleObject(child.0, 3000);
            }
        }
        run
    })();
    drop(guard);
    let cleanup = fs::remove_file(&output);
    match (result, cleanup) {
        (Ok(_), Err(e)) => Err(format!("probe log cleanup failed: {e}")),
        (result, _) => result,
    }
}

#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct HelperRequest {
    pub plan: InstallPlan,
    pub parent: ParentIdentity,
}
pub fn launch_helper(plan: &InstallPlan) -> Result<PathBuf, String> {
    plan.validate_for_launch()?;
    let parent = ParentIdentity::current()?;
    if parent.image != plan.target {
        return Err("install target must be the running HarborDock image".into());
    }
    let original = parent
        .image
        .parent()
        .ok_or("missing helper directory")?
        .join("harbor-update-installer.exe");
    package::verify_pe(&original)
        .map_err(|e| format!("安装助手不可用：{e}；需要发行包中的 harbor-update-installer.exe"))?;
    let helper = plan
        .prepared
        .directory
        .join("harbor-update-installer.exe.running");
    fs::copy(&original, &helper).map_err(|e| e.to_string())?;
    if hash_file(&helper)? != hash_file(&original)? {
        return Err("helper copy identity mismatch".into());
    }
    let request = plan.prepared.directory.join("install-request.json");
    atomic_json(
        &request,
        &HelperRequest {
            plan: plan.clone(),
            parent,
        },
    )?;
    let mut command = std::process::Command::new(&helper);
    command
        .arg("--apply")
        .arg(&request)
        .creation_flags(CREATE_NO_WINDOW)
        .stdin(std::process::Stdio::null())
        .stdout(std::process::Stdio::null())
        .stderr(std::process::Stdio::null());
    let child = command.spawn().map_err(|e| e.to_string())?;
    // The helper deliberately outlives the host, owns a bounded wait and writes
    // a persistent receipt next to the request. No detached download workers.
    drop(child);
    Ok(plan.prepared.directory.join("helper-result.json"))
}

use std::mem::size_of_val;
