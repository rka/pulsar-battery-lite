use crate::model::{self, Battery};
use std::{
    io,
    mem::zeroed,
    ptr::{null, null_mut},
    time::{Duration, Instant},
};
use windows_sys::{
    core::GUID,
    Win32::{
        Devices::{DeviceAndDriverInstallation::*, HumanInterfaceDevice::*},
        Foundation::*,
        Storage::FileSystem::*,
        System::{Threading::*, IO::*},
    },
};

const HID: GUID = GUID {
    data1: 0x4d1e55b2,
    data2: 0xf16f,
    data3: 0x11cf,
    data4: [0x88, 0xcb, 0, 0x11, 0x11, 0, 0, 0x30],
};
struct Handle(HANDLE);
impl Drop for Handle {
    fn drop(&mut self) {
        unsafe {
            CloseHandle(self.0);
        }
    }
}

// Each operation owns its handle, event, report buffer and OVERLAPPED until completion.
fn transfer(h: HANDLE, buffer: &mut [u8], write: bool, timeout: u32) -> io::Result<usize> {
    unsafe {
        let event = CreateEventW(null(), 1, 0, null());
        if event.is_null() {
            return Err(io::Error::last_os_error());
        }
        let event = Handle(event);
        let mut ov: OVERLAPPED = zeroed();
        ov.hEvent = event.0;
        let mut count = 0;
        let ok = if write {
            WriteFile(h, buffer.as_ptr(), buffer.len() as u32, &mut count, &mut ov)
        } else {
            ReadFile(
                h,
                buffer.as_mut_ptr(),
                buffer.len() as u32,
                &mut count,
                &mut ov,
            )
        };
        if ok == 0 {
            let code = GetLastError();
            if code != ERROR_IO_PENDING {
                return Err(io::Error::from_raw_os_error(code as i32));
            }
            if WaitForSingleObject(event.0, timeout) != WAIT_OBJECT_0 {
                CancelIoEx(h, &ov);
                // Cancellation must finish before either buffer or OVERLAPPED leaves scope.
                GetOverlappedResult(h, &ov, &mut count, 1);
                return Err(io::Error::new(
                    io::ErrorKind::TimedOut,
                    "HID query timed out",
                ));
            }
            if GetOverlappedResult(h, &ov, &mut count, 0) == 0 {
                return Err(io::Error::last_os_error());
            }
        }
        Ok(count as usize)
    }
}

fn exchange(h: HANDLE, cmd: u8) -> Result<[u8; 17], String> {
    let mut packet = model::request(cmd);
    let n = transfer(h, &mut packet, true, 400).map_err(|e| e.to_string())?;
    if n != 17 {
        return Err("Short HID write".into());
    }
    let start = Instant::now();
    while start.elapsed() < Duration::from_millis(600) {
        let mut reply = [0; 17];
        match transfer(h, &mut reply, false, 150) {
            Ok(17) if model::valid(&reply, cmd) => return Ok(reply),
            Err(e) if e.kind() != io::ErrorKind::TimedOut => return Err(e.to_string()),
            _ => (),
        }
    }
    Err("Mouse asleep or receiver did not answer".into())
}

fn paths() -> Result<Vec<u16>, String> {
    for _ in 0..4 {
        let mut len = 0;
        unsafe {
            if CM_Get_Device_Interface_List_SizeW(
                &mut len,
                &HID,
                null(),
                CM_GET_DEVICE_INTERFACE_LIST_PRESENT,
            ) != CR_SUCCESS
            {
                return Err("Cannot enumerate HID interfaces".into());
            }
            let mut buf = vec![0; len as usize];
            let result = CM_Get_Device_Interface_ListW(
                &HID,
                null(),
                buf.as_mut_ptr(),
                len,
                CM_GET_DEVICE_INTERFACE_LIST_PRESENT,
            );
            if result == CR_SUCCESS {
                return Ok(buf);
            }
            if result != CR_BUFFER_SMALL {
                return Err("Cannot read HID interface list".into());
            }
        }
    }
    Err("USB device list changed; try again".into())
}

pub fn read_battery() -> Result<Battery, String> {
    let list = paths()?;
    let mut error = "Pulsar receiver not found".to_string();
    for path in list.split(|c| *c == 0).filter(|p| !p.is_empty()) {
        if !String::from_utf16_lossy(path)
            .to_ascii_lowercase()
            .contains("vid_3710&")
        {
            continue;
        }
        let mut path = path.to_vec();
        path.push(0);
        unsafe {
            let h = CreateFileW(
                path.as_ptr(),
                0,
                FILE_SHARE_READ | FILE_SHARE_WRITE,
                null(),
                OPEN_EXISTING,
                0,
                null_mut(),
            );
            if h == INVALID_HANDLE_VALUE {
                continue;
            }
            let meta = Handle(h);
            let mut pre = 0;
            if !HidD_GetPreparsedData(meta.0, &mut pre) {
                continue;
            }
            let mut caps: HIDP_CAPS = zeroed();
            let status = HidP_GetCaps(pre, &mut caps);
            HidD_FreePreparsedData(pre);
            if status != 0x110000
                || caps.UsagePage != 0xff02
                || caps.Usage != 2
                || caps.InputReportByteLength != 17
                || caps.OutputReportByteLength != 17
            {
                continue;
            }
            let h = CreateFileW(
                path.as_ptr(),
                GENERIC_READ | GENERIC_WRITE,
                FILE_SHARE_READ | FILE_SHARE_WRITE,
                null(),
                OPEN_EXISTING,
                FILE_FLAG_OVERLAPPED,
                null_mut(),
            );
            if h == INVALID_HANDLE_VALUE {
                error = "Receiver busy or access denied".into();
                continue;
            }
            let h = Handle(h);
            let attempt = (|| {
                let Some(name) = model::identify(&exchange(h.0, 1)?) else {
                    return Err("Receiver is paired to an unsupported mouse".into());
                };
                let online = exchange(h.0, 3)?;
                if online[6] != 1 || online[10] != 0 {
                    return Err("Mouse asleep or disconnected".into());
                }
                model::battery(&exchange(h.0, 4)?, name)
                    .ok_or_else(|| "Battery unavailable (mouse asleep or invalid response)".into())
            })();
            match attempt {
                Ok(b) => return Ok(b),
                Err(e) => error = e,
            }
        }
    }
    Err(error)
}
