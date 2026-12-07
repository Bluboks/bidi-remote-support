// Bid-i modifications, 2026-12-07. AGPL-3.0, see LICENCE and UPSTREAM.md.
use crate::{core_main::CoreMainAction, ipc::Data};
use hbb_common::{
    anyhow::{anyhow, bail, Context, Result},
    config::{self, Config},
    log,
    tokio::{self, sync::mpsc},
};
use serde::Serialize;
use std::{
    collections::BTreeMap,
    io, mem,
    os::windows::ffi::OsStrExt,
    sync::{
        atomic::{AtomicBool, Ordering},
        Mutex,
    },
};
use winapi::{
    shared::winerror::{ERROR_ALREADY_EXISTS, ERROR_CANCELLED, ERROR_INVALID_PARAMETER},
    um::{
        errhandlingapi::GetLastError,
        handleapi::CloseHandle,
        processthreadsapi::{GetCurrentProcess, OpenProcess, OpenProcessToken},
        securitybaseapi::GetTokenInformation,
        shellapi::{ShellExecuteExW, SEE_MASK_NOASYNC, SEE_MASK_NOCLOSEPROCESS, SHELLEXECUTEINFOW},
        synchapi::{CreateMutexW, WaitForSingleObject},
        winbase::WAIT_OBJECT_0,
        winnt::{TokenElevationType, SYNCHRONIZE, TOKEN_QUERY},
        winuser::{MessageBoxW, MB_ICONERROR, MB_SETFOREGROUND, SW_SHOWNORMAL},
    },
};

const HOST: &str = env!("RENDEZVOUS_SERVER");
pub const KEY: &str = env!("RS_PUB_KEY");
const APP: &str = "Bid-i Remote Support";
const ELEVATION_ARG: &str = "--bidi-elevation-restart";

#[derive(Serialize)]
struct Request {
    #[serde(skip)]
    tx: mpsc::UnboundedSender<Data>,
    name: String,
    peer_id: String,
    authorized: bool,
    sent: bool,
}

lazy_static::lazy_static! {
    static ref REQUESTS: Mutex<BTreeMap<i32, Request>> = Mutex::default();
    static ref ERROR: Mutex<String> = Mutex::default();
    static ref RELAY_ERROR: Mutex<String> = Mutex::default();
}

static ELEVATING: AtomicBool = AtomicBool::new(false);

pub fn relay_status(error: Option<String>) {
    *RELAY_ERROR.lock().unwrap() = error.unwrap_or_default();
}

pub fn rendezvous_error(error: &str) {
    log::warn!("{error}");
    *ERROR.lock().unwrap() = error.to_owned();
}

pub fn start() -> Option<CoreMainAction> {
    match initialize() {
        Ok(()) => Some(CoreMainAction::StartUi(vec![])),
        Err(err) => {
            log::error!("Bid-i startup: {err:#}");
            let error: Vec<_> = format!("{err:#}").encode_utf16().chain(Some(0)).collect();
            let title: Vec<_> = "Bid-i 원격지원".encode_utf16().chain(Some(0)).collect();
            unsafe {
                MessageBoxW(
                    std::ptr::null_mut(),
                    error.as_ptr(),
                    title.as_ptr(),
                    MB_ICONERROR | MB_SETFOREGROUND,
                );
            }
            std::process::exit(66);
        }
    }
}

fn initialize() -> Result<()> {
    let args: Vec<_> = std::env::args().skip(1).collect();
    match args.as_slice() {
        [] => {}
        [flag, old_pid] if flag == ELEVATION_ARG => {
            if !crate::platform::is_elevated(None)? {
                bail!("관리자 권한으로 승인한 앱에서만 다시 시작할 수 있습니다.");
            }
            wait_for_old_process(
                old_pid
                    .parse()
                    .context("이전 앱 프로세스 번호가 잘못됐습니다")?,
            )?;
        }
        _ => bail!("Bid-i 원격지원은 명령줄 동작과 설치를 지원하지 않습니다."),
    }
    lock_receiver()?;
    // Set identity before any Config lazy static resolves its path.
    *config::APP_NAME.write().unwrap() = APP.to_owned();
    *config::EXE_RENDEZVOUS_SERVER.write().unwrap() = HOST.to_owned();
    hbb_common::init_log(false, "");
    Config::set_socks(None);
    if HOST != "remote.bidi.co.kr"
        || crate::decode64(KEY).context("잘못된 서버 공개키")?.len() != 32
    {
        bail!("서버 호스트 또는 공개키가 잘못된 빌드입니다.");
    }
    crate::common::init_sodium();
    config::HARD_SETTINGS.write().unwrap().extend(
        [
            "disable-installation",
            "disable-account",
            "disable-settings",
        ]
        .map(|name| (name.to_owned(), "Y".to_owned())),
    );
    config::HARD_SETTINGS
        .write()
        .unwrap()
        .insert("conn-type".into(), "incoming".into());
    config::OVERWRITE_SETTINGS.write().unwrap().extend(
        [
            ("approve-mode", "click"),
            ("verification-method", "use-temporary-password"),
            ("custom-rendezvous-server", HOST),
            ("relay-server", "remote.bidi.co.kr:21117"),
            ("key", KEY),
            ("direct-server", "N"),
            ("allow-websocket", "N"),
            ("enable-ipv6-punch", "N"),
            ("enable-udp-punch", "N"),
            ("stop-service", "N"),
            ("access-mode", "custom"),
        ]
        .map(|(key, value)| (key.to_owned(), value.to_owned())),
    );
    std::thread::Builder::new()
        .name("bidi-rendezvous".into())
        .spawn(run)?;
    Ok(())
}

#[hbb_common::tokio::main(flavor = "multi_thread")]
async fn run() {
    crate::RendezvousMediator::start_all().await;
}

pub async fn handle_consent(
    mut input: mpsc::UnboundedReceiver<Data>,
    output: mpsc::UnboundedSender<Data>,
) {
    let mut current = None;
    while let Some(data) = input.recv().await {
        match data {
            Data::Login {
                id,
                name,
                peer_id,
                authorized,
                ..
            } => {
                if current.is_none() && !authorized {
                    let mut requests = REQUESTS.lock().unwrap();
                    if !requests.is_empty() || ELEVATING.load(Ordering::SeqCst) {
                        if let Err(err) = output.send(Data::Close) {
                            log::warn!("Bid-i concurrent request closed before rejection: {err}");
                        }
                        return;
                    }
                    current = Some(id);
                    requests.insert(
                        id,
                        Request {
                            tx: output.clone(),
                            name,
                            peer_id,
                            authorized: false,
                            sent: false,
                        },
                    );
                }
            }
            Data::Close | Data::Disconnected => break,
            _ => {}
        }
    }
    if let Some(id) = current {
        REQUESTS.lock().unwrap().remove(&id);
    }
}

// Update only after the transport accepts a video frame.
pub fn sharing(id: i32) {
    if let Some(request) = REQUESTS.lock().unwrap().get_mut(&id) {
        request.authorized = true;
    }
}

pub fn decide(id: i32, accept: bool) -> Result<()> {
    let mut requests = REQUESTS.lock().unwrap();
    let request = requests
        .get_mut(&id)
        .ok_or_else(|| anyhow!("연결 요청이 이미 종료되었습니다."))?;
    if accept && (request.sent || request.authorized) {
        bail!("이미 처리한 연결 요청입니다.");
    }
    request
        .tx
        .send(if accept { Data::Authorize } else { Data::Close })
        .context("연결 요청이 이미 종료되었습니다.")?;
    request.sent = true;
    Ok(())
}

pub fn status() -> String {
    let online = config::get_online_state();
    let registered = online > 0 && Config::get_key_confirmed();
    let relay_error = RELAY_ERROR.lock().unwrap().clone();
    let error = if !relay_error.is_empty() {
        relay_error
    } else if !registered {
        ERROR.lock().unwrap().clone()
    } else {
        String::new()
    };
    serde_json::json!({
        "ready": registered && error.is_empty(),
        "id": Config::get_id(),
        "error": error,
        "requests": &*REQUESTS.lock().unwrap(),
        "version": crate::VERSION,
        "source": env!("BIDI_SOURCE_TAG"),
        "unsigned": env!("BIDI_SIGN_MODE") == "none",
    })
    .to_string()
}

pub fn reconnect() {
    ERROR.lock().unwrap().clear();
    relay_status(None);
    Config::reset_online();
    crate::RendezvousMediator::restart();
}

pub fn elevation_kind() -> Result<&'static str> {
    // TokenElevationTypeFull=2 (already elevated), Limited=3 (split-token admin).
    let mut token = std::ptr::null_mut();
    if unsafe { OpenProcessToken(GetCurrentProcess(), TOKEN_QUERY, &mut token) } == 0 {
        return Err(io::Error::last_os_error().into());
    }
    let mut kind: u32 = 0;
    let mut size: u32 = 0;
    let ok = unsafe {
        GetTokenInformation(
            token,
            TokenElevationType,
            (&mut kind as *mut u32).cast(),
            4,
            &mut size,
        )
    };
    let error = io::Error::last_os_error();
    unsafe {
        CloseHandle(token);
    }
    if ok == 0 {
        return Err(error.into());
    }
    if crate::platform::is_elevated(None)? {
        Ok("elevated")
    } else if kind == 3 {
        Ok("consent")
    } else {
        Ok("credentials")
    }
}

pub fn elevate() -> Result<()> {
    {
        let requests = REQUESTS.lock().unwrap();
        if !requests.is_empty() {
            bail!("연결을 끊거나 요청을 거절한 뒤 관리자 권한으로 다시 여세요.");
        }
        if ELEVATING.swap(true, Ordering::SeqCst) {
            bail!("이미 Windows 관리자 권한 요청이 열려 있습니다.");
        }
    }
    let result = elevate_portable();
    ELEVATING.store(false, Ordering::SeqCst);
    result
}

fn elevate_portable() -> Result<()> {
    let launcher = std::env::var_os("BIDI_PORTABLE_LAUNCHER")
        .ok_or_else(|| anyhow!("처음 받은 Bid-i 포터블 EXE부터 실행해 주세요."))?;
    let launcher = std::path::PathBuf::from(launcher);
    if !launcher.is_absolute() || !launcher.is_file() {
        bail!("처음 실행한 Bid-i 포터블 EXE를 찾지 못했습니다.");
    }
    let exe: Vec<_> = launcher.as_os_str().encode_wide().chain(Some(0)).collect();
    let args: Vec<_> = format!("{ELEVATION_ARG} {}", std::process::id())
        .encode_utf16()
        .chain(Some(0))
        .collect();
    let verb: Vec<_> = "runas".encode_utf16().chain(Some(0)).collect();
    let mut exec: SHELLEXECUTEINFOW = unsafe { mem::zeroed() };
    exec.cbSize = mem::size_of::<SHELLEXECUTEINFOW>() as u32;
    exec.fMask = SEE_MASK_NOCLOSEPROCESS | SEE_MASK_NOASYNC;
    exec.lpVerb = verb.as_ptr();
    exec.lpFile = exe.as_ptr();
    exec.lpParameters = args.as_ptr();
    exec.nShow = SW_SHOWNORMAL;
    if unsafe { ShellExecuteExW(&mut exec) } == 0 {
        let error = io::Error::last_os_error();
        return Err(match error.raw_os_error() {
            Some(code) if code == ERROR_CANCELLED as i32 =>
                anyhow!("고객이 Windows 관리자 권한 요청을 취소했습니다. ({error})"),
            Some(5 | 577 | 740 | 1260) =>
                anyhow!("미서명 파일 또는 Windows 정책으로 실행이 차단됐을 수 있습니다. 정책을 바꾸지 말고 관리자에게 문의해 주세요. ({error})"),
            _ => anyhow!("Windows 관리자 권한 실행을 시작하지 못했습니다. ({error})"),
        });
    }
    if exec.hProcess.is_null() {
        bail!("Windows가 시작한 앱의 프로세스 핸들을 반환하지 않았습니다.");
    }
    unsafe {
        CloseHandle(exec.hProcess);
    }
    std::process::exit(0)
}

fn wait_for_old_process(pid: u32) -> Result<()> {
    if pid == std::process::id() || pid == 0 {
        bail!("이전 앱 프로세스 번호가 잘못됐습니다.");
    }
    let previous = unsafe { OpenProcess(SYNCHRONIZE, 0, pid) };
    if previous.is_null() {
        let err = io::Error::last_os_error();
        if err.raw_os_error() == Some(ERROR_INVALID_PARAMETER as i32) {
            return Ok(()); // The original process has already closed.
        }
        return Err(err).context("기존 원격지원 창의 종료 상태를 확인하지 못했습니다.");
    }
    let result = unsafe { WaitForSingleObject(previous, 8_000) };
    unsafe {
        CloseHandle(previous);
    }
    if result != WAIT_OBJECT_0 {
        bail!("기존 원격지원 창이 닫히지 않았습니다. Windows 대기 결과 {result}");
    }
    Ok(())
}

fn lock_receiver() -> Result<()> {
    let name: Vec<_> = "Local\\Bid-i Remote Support receiver"
        .encode_utf16()
        .chain(Some(0))
        .collect();
    let lock = unsafe { CreateMutexW(std::ptr::null_mut(), 0, name.as_ptr()) };
    let status = unsafe { GetLastError() };
    if lock.is_null() {
        return Err(io::Error::from_raw_os_error(status as i32))
            .context("기존 원격지원 실행을 확인하지 못했습니다.");
    }
    if status == ERROR_ALREADY_EXISTS {
        unsafe {
            CloseHandle(lock);
        }
        bail!("Bid-i 원격지원 창이 이미 열려 있습니다.");
    }
    // Windows releases this named mutex handle when the receiver process exits.
    Ok(())
}
