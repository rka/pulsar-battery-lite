//! One-click updates from this project's public GitHub releases.
//!
//! Every release carries `latest.txt` ("<version> <sha256 of the exe>"). The app
//! reads it once a day; nothing is downloaded or replaced until the user asks.
//! The hash catches damaged downloads; trust rests on HTTPS and the GitHub account.
use crate::tray::wide;
use std::{
    fs, io,
    path::{Path, PathBuf},
    process::{Child, Command},
    ptr::{null, null_mut},
};
use windows_sys::Win32::{
    Foundation::*,
    Networking::WinHttp::*,
    Security::Cryptography::{BCryptHash, BCRYPT_SHA256_ALG_HANDLE},
    System::Threading::*,
};

pub const CURRENT: &str = env!("CARGO_PKG_VERSION");
const REPO: &str = "/rka/pulsar-battery-lite/releases";
const EXE: &str = "pulsar-battery-lite.exe";
const MAX_EXE: usize = 20_000_000;
const START_TIMEOUT_MS: u32 = 30_000;

#[derive(Clone, Debug, PartialEq)]
pub struct Release {
    pub version: String,
    hash: [u8; 32],
}

fn version(text: &str) -> Option<[u32; 3]> {
    let mut parts = text.split('.').map(|p| {
        (!p.is_empty() && p.bytes().all(|b| b.is_ascii_digit()))
            .then(|| p.parse().ok())
            .flatten()
    });
    let v = [parts.next()??, parts.next()??, parts.next()??];
    parts.next().is_none().then_some(v)
}

fn parse(manifest: &str) -> Option<Release> {
    let mut words = manifest.split_whitespace();
    let (v, hex) = (words.next()?, words.next()?);
    version(v)?;
    if words.next().is_some() || hex.len() != 64 || !hex.bytes().all(|b| b.is_ascii_hexdigit()) {
        return None;
    }
    let mut hash = [0; 32];
    for (i, byte) in hash.iter_mut().enumerate() {
        *byte = u8::from_str_radix(&hex[i * 2..i * 2 + 2], 16).ok()?;
    }
    Some(Release {
        version: v.into(),
        hash,
    })
}

/// The latest release if it is newer than this build.
pub fn check() -> Result<Option<Release>, String> {
    let body = get(&format!("{REPO}/latest/download/latest.txt"), 1000)?;
    let release = std::str::from_utf8(&body)
        .ok()
        .and_then(parse)
        .ok_or("Unexpected reply from the update server")?;
    Ok((version(&release.version) > version(CURRENT)).then_some(release))
}

fn sibling(exe: &Path, kind: &str) -> PathBuf {
    exe.with_extension(format!("{kind}.exe"))
}

/// Downloads and verifies a release beside the running exe.
pub fn download(release: &Release, exe: &Path) -> Result<(), String> {
    let path = format!("{REPO}/download/v{}/{EXE}", release.version);
    let body = get(&path, MAX_EXE)?;
    if sha256(&body)? != release.hash {
        return Err("The download was damaged".into());
    }
    fs::write(sibling(exe, "new"), body).map_err(|e| format!("Cannot save the update: {e}"))
}

/// Puts the downloaded exe in place and keeps the running one as `*.old.exe`.
/// Windows allows a running exe to be renamed, though not overwritten.
pub fn swap(exe: &Path) -> io::Result<()> {
    let old = sibling(exe, "old");
    match fs::remove_file(&old) {
        Err(e) if e.kind() != io::ErrorKind::NotFound => return Err(e),
        _ => (),
    }
    fs::rename(exe, &old)?;
    fs::rename(sibling(exe, "new"), exe).inspect_err(|_| {
        let _ = fs::rename(&old, exe);
    })
}

fn roll_back(exe: &Path) -> io::Result<()> {
    fs::remove_file(exe)?;
    fs::rename(sibling(exe, "old"), exe)
}

fn started_event() -> Vec<u16> {
    wide("Local\\PulsarBatteryLite-started")
}

/// Tells a waiting previous version that this one is up.
pub fn report_started() {
    unsafe {
        let event = OpenEventW(EVENT_MODIFY_STATE, 0, started_event().as_ptr());
        if !event.is_null() {
            SetEvent(event);
            CloseHandle(event);
        }
    }
}

/// Starts the swapped-in exe and returns to the old one if it does not come up.
/// Call after the tray icon and the single-instance lock are released.
pub fn relaunch(exe: &Path) -> Result<(), String> {
    unsafe {
        let event = CreateEventW(null(), 1, 0, started_event().as_ptr());
        let started = Command::new(exe).spawn().is_ok_and(|mut child| {
            let ok = came_up(event, &child);
            if !ok {
                let _ = child.kill();
                let _ = child.wait();
            }
            ok
        });
        if !event.is_null() {
            CloseHandle(event);
        }
        if started {
            return Ok(());
        }
    }
    roll_back(exe).map_err(|e| format!("The update failed and could not be undone: {e}"))?;
    Command::new(exe)
        .arg("--update-failed")
        .spawn()
        .map(drop)
        .map_err(|e| format!("The update was undone, but the app did not restart: {e}"))
}

unsafe fn came_up(event: HANDLE, child: &Child) -> bool {
    use std::os::windows::io::AsRawHandle;
    if event.is_null() {
        return false;
    }
    // Whichever is first: the new version reports in, or it exits.
    let handles = [event, child.as_raw_handle() as HANDLE];
    WaitForMultipleObjects(2, handles.as_ptr(), 0, START_TIMEOUT_MS) == WAIT_OBJECT_0
}

fn sha256(data: &[u8]) -> Result<[u8; 32], String> {
    let mut hash = [0; 32];
    let status = unsafe {
        BCryptHash(
            BCRYPT_SHA256_ALG_HANDLE,
            null(),
            0,
            data.as_ptr(),
            data.len() as u32,
            hash.as_mut_ptr(),
            32,
        )
    };
    if status != 0 {
        return Err(format!("Cannot verify the download ({status:#x})"));
    }
    Ok(hash)
}

struct Internet(*mut core::ffi::c_void);
impl Internet {
    fn new(handle: *mut core::ffi::c_void) -> Result<Self, String> {
        if handle.is_null() {
            Err(offline())
        } else {
            Ok(Self(handle))
        }
    }
}
impl Drop for Internet {
    fn drop(&mut self) {
        unsafe {
            WinHttpCloseHandle(self.0);
        }
    }
}

fn offline() -> String {
    format!("Cannot reach GitHub ({})", unsafe { GetLastError() })
}

/// (host, port, HTTPS flag). Debug builds can test against a local server.
fn server() -> (String, u16, WINHTTP_OPEN_REQUEST_FLAGS) {
    #[cfg(debug_assertions)]
    if let Some(port) = std::env::var("PULSAR_UPDATE_TEST_PORT")
        .ok()
        .and_then(|p| p.parse().ok())
    {
        return ("127.0.0.1".into(), port, 0);
    }
    ("github.com".into(), 443, WINHTTP_FLAG_SECURE)
}

/// GET over HTTPS. WinHTTP follows GitHub's redirects but never down to HTTP.
fn get(path: &str, limit: usize) -> Result<Vec<u8>, String> {
    let (host, port, flags) = server();
    unsafe {
        let session = Internet::new(WinHttpOpen(
            wide("pulsar-battery-lite").as_ptr(),
            WINHTTP_ACCESS_TYPE_AUTOMATIC_PROXY,
            null(),
            null(),
            0,
        ))?;
        WinHttpSetTimeouts(session.0, 10_000, 10_000, 10_000, 30_000);
        let connection = Internet::new(WinHttpConnect(session.0, wide(&host).as_ptr(), port, 0))?;
        let request = Internet::new(WinHttpOpenRequest(
            connection.0,
            wide("GET").as_ptr(),
            wide(path).as_ptr(),
            null(),
            null(),
            null(),
            flags,
        ))?;
        if WinHttpSendRequest(request.0, null(), 0, null(), 0, 0, 0) == 0
            || WinHttpReceiveResponse(request.0, null_mut()) == 0
        {
            return Err(offline());
        }
        let (mut status, mut size) = (0u32, 4u32);
        if WinHttpQueryHeaders(
            request.0,
            WINHTTP_QUERY_STATUS_CODE | WINHTTP_QUERY_FLAG_NUMBER,
            null(),
            (&mut status as *mut u32).cast(),
            &mut size,
            null_mut(),
        ) == 0
        {
            return Err(offline());
        }
        if status != 200 {
            return Err(format!("GitHub answered with error {status}"));
        }
        let mut body = Vec::new();
        let mut chunk = [0u8; 16384];
        loop {
            let mut read = 0;
            if WinHttpReadData(
                request.0,
                chunk.as_mut_ptr().cast(),
                chunk.len() as u32,
                &mut read,
            ) == 0
            {
                return Err(offline());
            }
            if read == 0 {
                return Ok(body);
            }
            body.extend_from_slice(&chunk[..read as usize]);
            if body.len() > limit {
                return Err("The download is larger than expected".into());
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn versions_compare_by_number() {
        assert!(version("0.10.0") > version("0.9.9"));
        assert!(version(CURRENT).is_some());
        for bad in ["", "1.2", "1.2.3.4", "1.2.x", "v1.2.3", "1..3", "1.+2.3"] {
            assert_eq!(version(bad), None, "{bad}");
        }
    }
    #[test]
    fn manifest_must_be_exactly_a_version_and_hash() {
        let hash = "0f".repeat(32);
        let r = parse(&format!("1.2.3 {hash}\r\n")).unwrap();
        assert_eq!((r.version.as_str(), r.hash), ("1.2.3", [15; 32]));
        assert!(parse(&format!("../x {hash}")).is_none());
        assert!(parse(&format!("1.2.3 {}", &hash[1..])).is_none());
        assert!(parse(&format!("1.2.3 {}", "é".repeat(32))).is_none());
        assert!(parse(&format!("1.2.3 {hash} more")).is_none());
        assert!(parse("<html>").is_none());
    }
    #[test]
    fn hashes_like_everyone_else() {
        let hex: String = sha256(b"abc")
            .unwrap()
            .iter()
            .map(|b| format!("{b:02x}"))
            .collect();
        assert_eq!(
            hex,
            "ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad"
        );
    }
    #[test]
    fn swap_and_roll_back_keep_a_working_exe() {
        let dir = std::env::temp_dir().join(format!("pulsar-update-test-{}", std::process::id()));
        fs::create_dir_all(&dir).unwrap();
        let exe = dir.join(EXE);
        let read = |p: &Path| fs::read_to_string(p).unwrap();
        fs::write(&exe, "one").unwrap();
        assert!(swap(&exe).is_err()); // nothing downloaded
        assert_eq!(read(&exe), "one");
        for (new, old) in [("two", "one"), ("three", "two")] {
            fs::write(sibling(&exe, "new"), new).unwrap();
            swap(&exe).unwrap();
            assert_eq!(read(&exe), new);
            assert_eq!(read(&sibling(&exe, "old")), old);
        }
        roll_back(&exe).unwrap();
        assert_eq!(read(&exe), "two");
        fs::remove_dir_all(dir).unwrap();
    }
}
