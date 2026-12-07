// Bid-i modifications, 2026-12-07. AGPL-3.0, see UPSTREAM.md.
use crate::bin_reader::BinaryReader;
use std::{
    ffi::OsString,
    fs, io, mem,
    os::windows::ffi::OsStrExt,
    path::{Path, PathBuf},
    process::Command,
    ptr,
};
use winapi::{
    shared::{guiddef::GUID, sddl::ConvertStringSecurityDescriptorToSecurityDescriptorW},
    um::{
        combaseapi::CoCreateGuid,
        fileapi::CreateDirectoryW,
        handleapi::CloseHandle,
        minwinbase::SECURITY_ATTRIBUTES,
        processthreadsapi::{GetCurrentProcess, OpenProcessToken},
        securitybaseapi::GetTokenInformation,
        sysinfoapi::GetWindowsDirectoryW,
        winbase::LocalFree,
        winnt::{TokenElevation, TOKEN_ELEVATION, TOKEN_QUERY},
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
    let cleanup = fs::remove_dir_all(&staging).map_err(|e| {
        format!(
            "임시 앱 파일을 지우지 못했습니다. {}: {e}",
            staging.display()
        )
    });
    match (result, cleanup) {
        (Ok(status), Ok(())) => Ok(status),
        (Err(err), Ok(())) | (Ok(_), Err(err)) => Err(err),
        (Err(err), Err(cleanup)) => Err(format!("{err}\n{cleanup}")),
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
    let mut child = Command::new(child_exe)
        .current_dir(stage)
        .args(args)
        .env("BIDI_PORTABLE_LAUNCHER", launcher)
        .spawn()
        .map_err(|e| format!("원격지원 창을 열지 못했습니다. {e}"))?;
    unsafe {
        AllowSetForegroundWindow(child.id());
    }
    let status = child
        .wait()
        .map_err(|e| format!("원격지원 창 종료 확인에 실패했습니다. {e}"))?;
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
