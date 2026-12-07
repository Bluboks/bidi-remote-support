// Bid-i modifications, 2026-12-07. AGPL-3.0, see UPSTREAM.md.
use crate::bin_reader::BinaryReader;
use std::{
    ffi::OsString,
    fs, io, mem,
    os::windows::{
        ffi::OsStrExt,
        fs::MetadataExt,
        io::{AsRawHandle, FromRawHandle, OwnedHandle},
    },
    path::{Path, PathBuf},
    process::Command,
    ptr, thread,
    time::Duration,
};
use winapi::{
    shared::{guiddef::GUID, sddl::ConvertStringSecurityDescriptorToSecurityDescriptorW},
    um::{
        combaseapi::CoCreateGuid,
        fileapi::CreateDirectoryW,
        handleapi::CloseHandle,
        jobapi2::{AssignProcessToJobObject, CreateJobObjectW, SetInformationJobObject},
        minwinbase::SECURITY_ATTRIBUTES,
        processthreadsapi::{GetCurrentProcess, OpenProcessToken},
        securitybaseapi::GetTokenInformation,
        sysinfoapi::GetWindowsDirectoryW,
        winbase::LocalFree,
        winnt::{
            JobObjectExtendedLimitInformation, TokenElevation, FILE_ATTRIBUTE_REPARSE_POINT,
            JOBOBJECT_EXTENDED_LIMIT_INFORMATION, JOB_OBJECT_LIMIT_BREAKAWAY_OK,
            JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE, TOKEN_ELEVATION, TOKEN_QUERY,
        },
        winuser::{AllowSetForegroundWindow, MessageBoxW, MB_ICONERROR},
    },
};

const UAC_RESTART: &str = "--bidi-elevation-restart";

pub(crate) fn launch(args: &[String]) -> Result<std::process::ExitStatus, String> {
    let elevated =
        is_elevated().map_err(|e| format!("Windows 토큰 상태를 읽지 못했습니다. {e}"))?;
    match args {
        [] => {}
        [flag, pid] if flag == UAC_RESTART && elevated && pid.parse::<u32>().is_ok() => {}
        _ => return Err("Bid-i 원격지원은 명령줄 동작과 설치를 지원하지 않습니다.".into()),
    }
    let reader = BinaryReader::bidi_embedded()?;
    let staging =
        new_stage(elevated).map_err(|e| format!("임시 앱 디렉터리를 만들지 못했습니다. {e}"))?;
    let result = run_staged(reader, &staging, args);
    let cleanup = remove_staging_dir(&staging);
    match (result, cleanup) {
        (Ok(status), Ok(())) => Ok(status),
        (Err(err), Ok(())) | (Ok(_), Err(err)) => Err(err),
        (Err(err), Err(cleanup)) => Err(format!("{err}\n{cleanup}")),
    }
}

fn remove_staging_dir(stage: &Path) -> Result<(), String> {
    remove_with_retry(|| fs::remove_dir_all(stage), thread::sleep)
        .map_err(|error| staging_cleanup_error(stage, &error))
}

fn staging_cleanup_error(stage: &Path, error: &io::Error) -> String {
    let code = error
        .raw_os_error()
        .map_or_else(|| "없음".to_owned(), |code| code.to_string());
    format!(
        "임시 앱 파일을 지우지 못했습니다. {}: {error}\nWindows 오류 코드: {code}\n남은 경로:\n{}",
        stage.display(),
        remaining_staging_paths(stage)
    )
}

fn is_transient_cleanup_error(error: &io::Error) -> bool {
    matches!(error.raw_os_error(), Some(5 | 32 | 33 | 145))
}

fn remove_with_retry(
    mut remove: impl FnMut() -> io::Result<()>,
    mut sleep: impl FnMut(Duration),
) -> io::Result<()> {
    // The delay budget is 7.95 seconds. A successful deletion never sleeps again.
    let mut delays = [50, 100, 150, 250, 400].into_iter().chain([500; 14]);
    loop {
        match remove() {
            Ok(()) => return Ok(()),
            Err(error) if error.kind() == io::ErrorKind::NotFound => return Ok(()),
            Err(error) if is_transient_cleanup_error(&error) => match delays.next() {
                Some(ms) => sleep(Duration::from_millis(ms)),
                None => return Err(error),
            },
            Err(error) => return Err(error),
        }
    }
}

fn remaining_staging_paths(stage: &Path) -> String {
    let mut pending = vec![stage.to_path_buf()];
    let mut lines = Vec::new();
    while let Some(path) = pending.pop() {
        let metadata = match fs::symlink_metadata(&path) {
            Ok(metadata) => metadata,
            Err(error) if error.kind() == io::ErrorKind::NotFound => continue,
            Err(error) => {
                lines.push(format!(
                    "{} [상태를 읽지 못했습니다: {error}]",
                    path.display()
                ));
                continue;
            }
        };
        lines.push(path.display().to_string());
        // Report reparse points, but do not enumerate paths outside the staging tree.
        if !metadata.is_dir() || metadata.file_attributes() & FILE_ATTRIBUTE_REPARSE_POINT != 0 {
            continue;
        }
        match fs::read_dir(&path) {
            Ok(entries) => {
                for entry in entries {
                    match entry {
                        Ok(entry) => pending.push(entry.path()),
                        Err(error) => lines.push(format!(
                            "{} [하위 항목을 읽지 못했습니다: {error}]",
                            path.display()
                        )),
                    }
                }
            }
            Err(error) => lines.push(format!(
                "{} [디렉터리를 읽지 못했습니다: {error}]",
                path.display()
            )),
        }
    }
    if lines.is_empty() {
        "오류 후 확인 시 남은 경로 없음".to_owned()
    } else {
        lines.sort();
        lines.join("\n")
    }
}

fn create_child_job() -> io::Result<OwnedHandle> {
    let raw_job = unsafe { CreateJobObjectW(ptr::null_mut(), ptr::null()) };
    if raw_job.is_null() {
        return Err(io::Error::last_os_error());
    }
    // SAFETY: CreateJobObjectW returned a valid, uniquely owned handle.
    let job = unsafe { OwnedHandle::from_raw_handle(raw_job.cast()) };
    let mut limits: JOBOBJECT_EXTENDED_LIMIT_INFORMATION = unsafe { mem::zeroed() };
    limits.BasicLimitInformation.LimitFlags =
        JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE | JOB_OBJECT_LIMIT_BREAKAWAY_OK;
    let ok = unsafe {
        SetInformationJobObject(
            job.as_raw_handle().cast(),
            JobObjectExtendedLimitInformation,
            (&mut limits as *mut JOBOBJECT_EXTENDED_LIMIT_INFORMATION).cast(),
            mem::size_of_val(&limits) as u32,
        )
    };
    if ok == 0 {
        Err(io::Error::last_os_error())
    } else {
        Ok(job)
    }
}

fn run_staged(
    reader: BinaryReader,
    stage: &Path,
    args: &[String],
) -> Result<std::process::ExitStatus, String> {
    for file in &reader.files {
        file.extract_bidi(stage)
            .map_err(|e| format!("포터블 파일을 풀지 못했습니다. {}: {e}", file.path))?;
    }
    let launcher = std::env::current_exe()
        .map_err(|e| format!("실행한 포터블 파일을 찾을 수 없습니다. {e}"))?;
    let child_exe = stage.join(reader.exe);
    let job = create_child_job()
        .map_err(|error| {
            eprintln!("포터블 자식 Job Object 설정 실패, 기존 종료 경로 사용: {error}")
        })
        .ok();
    let mut child = Command::new(child_exe)
        .current_dir(stage)
        .args(args)
        .env("BIDI_PORTABLE_LAUNCHER", launcher)
        .spawn()
        .map_err(|e| format!("원격지원 창을 열지 못했습니다. {e}"))?;
    let job = job.filter(|job| {
        let ok = unsafe {
            AssignProcessToJobObject(job.as_raw_handle().cast(), child.as_raw_handle().cast())
        };
        if ok == 0 {
            let error = io::Error::last_os_error();
            eprintln!("포터블 자식 Job Object 할당 실패, 기존 종료 경로 사용: {error}");
        }
        ok != 0
    });
    unsafe {
        AllowSetForegroundWindow(child.id());
    }
    let status = child.wait();
    // Closing this handle terminates descendants still in the job before staging cleanup.
    drop(job);
    let status = status.map_err(|e| format!("원격지원 창 종료 확인에 실패했습니다. {e}"))?;
    if status.success() || status.code() == Some(66) {
        Ok(status)
    } else {
        Err(format!("원격지원 창이 비정상 종료됐습니다. {status}"))
    }
}

fn is_elevated() -> io::Result<bool> {
    let mut token = ptr::null_mut();
    if unsafe { OpenProcessToken(GetCurrentProcess(), TOKEN_QUERY, &mut token) } == 0 {
        return Err(io::Error::last_os_error());
    }
    let mut elevation: TOKEN_ELEVATION = unsafe { mem::zeroed() };
    let mut returned = 0;
    let ok = unsafe {
        GetTokenInformation(
            token,
            TokenElevation,
            (&mut elevation as *mut TOKEN_ELEVATION).cast(),
            mem::size_of_val(&elevation) as u32,
            &mut returned,
        )
    };
    let error = io::Error::last_os_error();
    unsafe {
        CloseHandle(token);
    }
    if ok == 0 {
        Err(error)
    } else {
        Ok(elevation.TokenIsElevated != 0)
    }
}

fn new_stage(elevated: bool) -> io::Result<PathBuf> {
    let mut id: GUID = unsafe { mem::zeroed() };
    let result = unsafe { CoCreateGuid(&mut id) };
    if result != 0 {
        return Err(io::Error::from_raw_os_error(result));
    }
    let suffix = format!(
        "{:08x}{:04x}{:04x}{:016x}",
        id.Data1,
        id.Data2,
        id.Data3,
        u64::from_be_bytes(id.Data4)
    );
    let name = format!("bid-i-remote-support-{suffix}");
    if !elevated {
        let path = std::env::temp_dir().join(name);
        fs::create_dir(&path)?;
        return Ok(path);
    }

    // Do not elevate an extracted executable. A newly elevated bootstrap extracts into
    // an Administrators-owned directory with an inheritable DACL before loading any DLL.
    let mut win_dir = [0u16; 32768];
    let size = unsafe { GetWindowsDirectoryW(win_dir.as_mut_ptr(), win_dir.len() as u32) } as usize;
    if size == 0 || size >= win_dir.len() {
        return Err(io::Error::last_os_error());
    }
    use std::os::windows::ffi::OsStringExt;
    let path = PathBuf::from(OsString::from_wide(&win_dir[..size]))
        .join("Temp")
        .join(name);
    let wide: Vec<_> = path.as_os_str().encode_wide().chain(Some(0)).collect();
    let sddl: Vec<_> = "O:BAD:P(A;OICI;FA;;;SY)(A;OICI;FA;;;BA)"
        .encode_utf16()
        .chain(Some(0))
        .collect();
    let mut sd = ptr::null_mut();
    if unsafe {
        ConvertStringSecurityDescriptorToSecurityDescriptorW(
            sddl.as_ptr(),
            1,
            &mut sd,
            ptr::null_mut(),
        )
    } == 0
    {
        return Err(io::Error::last_os_error());
    }
    let mut attributes = SECURITY_ATTRIBUTES {
        nLength: mem::size_of::<SECURITY_ATTRIBUTES>() as u32,
        lpSecurityDescriptor: sd,
        bInheritHandle: 0,
    };
    let created = unsafe { CreateDirectoryW(wide.as_ptr(), &mut attributes) };
    let error = io::Error::last_os_error();
    unsafe {
        LocalFree(sd.cast());
    }
    if created == 0 {
        Err(error)
    } else {
        Ok(path)
    }
}

pub(crate) fn show_error(error: &str) {
    eprintln!("{error}");
    let message: Vec<u16> = error.encode_utf16().chain(Some(0)).collect();
    let title: Vec<u16> = "Bid-i 원격지원".encode_utf16().chain(Some(0)).collect();
    unsafe {
        MessageBoxW(
            ptr::null_mut(),
            message.as_ptr(),
            title.as_ptr(),
            MB_ICONERROR,
        );
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn retries_only_the_windows_cleanup_lock_codes() {
        for code in [5, 32, 33, 145] {
            assert!(is_transient_cleanup_error(&io::Error::from_raw_os_error(
                code
            )));
        }
        for code in [2, 3, 87] {
            assert!(!is_transient_cleanup_error(&io::Error::from_raw_os_error(
                code
            )));
        }
        assert!(!is_transient_cleanup_error(&io::Error::new(
            io::ErrorKind::PermissionDenied,
            "no Win32 code",
        )));
    }

    #[test]
    fn a_missing_staging_path_is_already_clean() {
        remove_with_retry(
            || Err(io::Error::new(io::ErrorKind::NotFound, "already removed")),
            |_| panic!("an absent path should not back off"),
        )
        .unwrap();
    }

    #[test]
    fn a_nontransient_error_is_returned_immediately() {
        let mut attempts = 0;
        let error = remove_with_retry(
            || {
                attempts += 1;
                Err(io::Error::from_raw_os_error(87))
            },
            |_| panic!("a permanent failure should not back off"),
        )
        .unwrap_err();
        assert_eq!(attempts, 1);
        assert_eq!(error.raw_os_error(), Some(87));
    }

    #[test]
    fn deletion_stops_retrying_after_a_lock_clears() {
        let mut outcomes = [Err(io::Error::from_raw_os_error(32)), Ok(())].into_iter();
        let mut delays = Vec::new();
        remove_with_retry(|| outcomes.next().unwrap(), |delay| delays.push(delay)).unwrap();
        assert_eq!(delays, [Duration::from_millis(50)]);
        assert!(outcomes.next().is_none());
    }

    #[test]
    fn a_persistent_lock_returns_the_last_error_after_the_bounded_backoff() {
        let mut attempts = 0;
        let mut delays = Vec::new();
        let error = remove_with_retry(
            || {
                attempts += 1;
                Err(io::Error::from_raw_os_error(if attempts == 20 {
                    145
                } else {
                    32
                }))
            },
            |delay| delays.push(delay),
        )
        .unwrap_err();
        assert_eq!(attempts, 20);
        assert_eq!(
            &delays[..5],
            &[50, 100, 150, 250, 400].map(Duration::from_millis)
        );
        assert_eq!(&delays[5..], &[Duration::from_millis(500); 14]);
        assert_eq!(
            delays.into_iter().sum::<Duration>(),
            Duration::from_millis(7_950)
        );
        assert_eq!(error.raw_os_error(), Some(145));
    }

    #[test]
    fn a_cleanup_failure_diagnoses_the_actual_remaining_paths_and_error_code() {
        let stage = new_stage(false).unwrap();
        let nested = stage.join("nested");
        let file = nested.join("in-use.dll");
        fs::create_dir(&nested).unwrap();
        fs::write(&file, b"test").unwrap();
        let message = staging_cleanup_error(&stage, &io::Error::from_raw_os_error(32));
        fs::remove_dir_all(&stage).unwrap();
        assert!(message.contains("Windows 오류 코드: 32"));
        assert!(message.lines().any(|line| line == nested.to_string_lossy()));
        assert!(message.lines().any(|line| line == file.to_string_lossy()));
    }
}
