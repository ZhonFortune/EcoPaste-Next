const EXIT_ARG: &str = "--ecopaste-exit-for-dev";

/// Recognizes the dedicated single-instance request without matching file-open arguments.
pub fn is_exit_request(args: &[String]) -> bool {
    matches!(args, [_, request] if request == EXIT_ARG)
}

#[cfg(dev)]
const EXIT_TIMEOUT_MS: u32 = 5_000;

#[cfg(all(dev, target_os = "windows"))]
/// Requests a normal shutdown through Tauri's single-instance window and waits for the process.
pub fn wait_for_release(identifier: &str) -> anyhow::Result<()> {
    use std::os::windows::io::{FromRawHandle, OwnedHandle};

    use anyhow::{bail, ensure, Context};
    use windows::core::{HRESULT, PCWSTR};
    use windows::Win32::Foundation::{ERROR_FILE_NOT_FOUND, LPARAM, WAIT_OBJECT_0, WPARAM};
    use windows::Win32::System::DataExchange::COPYDATASTRUCT;
    use windows::Win32::System::Threading::{
        OpenMutexW, OpenProcess, WaitForSingleObject, PROCESS_SYNCHRONIZE,
        SYNCHRONIZATION_SYNCHRONIZE,
    };
    use windows::Win32::UI::WindowsAndMessaging::{
        FindWindowW, GetWindowThreadProcessId, SendMessageTimeoutW, SMTO_ABORTIFHUNG, WM_COPYDATA,
    };

    let wide = |suffix: &str| {
        format!("{identifier}{suffix}")
            .encode_utf16()
            .chain(std::iter::once(0))
            .collect::<Vec<_>>()
    };
    let class = wide("-sic");
    let window = wide("-siw");
    let target = unsafe { FindWindowW(PCWSTR(class.as_ptr()), PCWSTR(window.as_ptr())) };
    if target.0 == 0 {
        let mutex = wide("-sim");
        match unsafe { OpenMutexW(SYNCHRONIZATION_SYNCHRONIZE, false, PCWSTR(mutex.as_ptr())) } {
            Err(err) if err.code() == HRESULT::from_win32(ERROR_FILE_NOT_FOUND.0) => return Ok(()),
            Err(err) => return Err(err).context("could not check the EcoPaste instance lock"),
            Ok(handle) => {
                drop(unsafe { OwnedHandle::from_raw_handle(handle.0 as _) });
                bail!("the running EcoPaste is not ready to receive an exit request");
            }
        }
    }

    let mut pid = 0;
    unsafe { GetWindowThreadProcessId(target, Some(&mut pid)) };
    ensure!(pid != 0, "could not identify the running EcoPaste process");
    let process = unsafe { OpenProcess(PROCESS_SYNCHRONIZE, false, pid) }
        .context("could not open the running EcoPaste process")?;
    let _process_handle = unsafe { OwnedHandle::from_raw_handle(process.0 as _) };

    let payload = format!("|EcoPaste|{EXIT_ARG}\0");
    let message = COPYDATASTRUCT {
        dwData: SINGLE_INSTANCE_COPY_DATA,
        cbData: payload.len() as u32,
        lpData: payload.as_ptr().cast_mut().cast(),
    };
    let sent = unsafe {
        SendMessageTimeoutW(
            target,
            WM_COPYDATA,
            WPARAM(0),
            LPARAM(std::ptr::from_ref(&message) as isize),
            SMTO_ABORTIFHUNG,
            EXIT_TIMEOUT_MS,
            None,
        )
    };
    if sent.0 == 0 {
        ensure!(
            unsafe { WaitForSingleObject(process, 0) } == WAIT_OBJECT_0,
            "could not deliver the exit request"
        );
        return Ok(());
    }

    ensure!(
        unsafe { WaitForSingleObject(process, EXIT_TIMEOUT_MS) } == WAIT_OBJECT_0,
        "the running EcoPaste did not exit in time"
    );
    Ok(())
}

#[cfg(all(dev, target_os = "macos"))]
/// Requests a normal shutdown through Tauri's single-instance socket and waits for its removal.
pub fn wait_for_release(identifier: &str) -> anyhow::Result<()> {
    use std::io::{ErrorKind, Write};
    use std::os::unix::net::UnixStream;
    use std::path::Path;
    use std::time::{Duration, Instant};

    use anyhow::{ensure, Context};

    let name = format!("{}_si.sock", identifier.replace(['.', '-'], "_"));
    let socket = Path::new("/tmp").join(name);
    let mut stream = match UnixStream::connect(&socket) {
        Ok(stream) => stream,
        Err(err)
            if matches!(
                err.kind(),
                ErrorKind::NotFound | ErrorKind::ConnectionRefused
            ) =>
        {
            return Ok(());
        }
        Err(err) => return Err(err).context("could not connect to the running EcoPaste"),
    };

    let timeout = Duration::from_millis(u64::from(EXIT_TIMEOUT_MS));
    stream.set_write_timeout(Some(timeout))?;
    stream.write_all(format!("\0\0EcoPaste\0{EXIT_ARG}").as_bytes())?;
    drop(stream);

    let deadline = Instant::now() + timeout;
    loop {
        match socket.symlink_metadata() {
            Err(err) if err.kind() == ErrorKind::NotFound => return Ok(()),
            Err(err) => return Err(err).context("could not check the EcoPaste instance socket"),
            Ok(_) => {}
        }
        ensure!(
            Instant::now() < deadline,
            "the running EcoPaste did not exit in time"
        );
        std::thread::sleep(Duration::from_millis(50));
    }
}

/// Legacy argument message ID used by the locked Tauri single-instance plugin on Windows.
#[cfg(all(dev, target_os = "windows"))]
const SINGLE_INSTANCE_COPY_DATA: usize = 1542;

#[cfg(test)]
mod tests {
    use super::{is_exit_request, EXIT_ARG};

    #[test]
    fn recognizes_only_the_standalone_exit_request() {
        let launch = String::from("EcoPaste");
        let request = String::from(EXIT_ARG);
        let backup = String::from("history.ecopastebak");

        assert!(is_exit_request(&[launch.clone(), request.clone()]));
        assert!(!is_exit_request(&[launch.clone(), backup.clone()]));
        assert!(!is_exit_request(&[launch, request, backup]));
    }
}
