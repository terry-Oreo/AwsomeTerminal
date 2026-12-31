use std::{
    env, fs, io,
    os::windows::{
        ffi::OsStringExt,
        io::{AsRawHandle, AsRawSocket, FromRawHandle, OwnedHandle},
    },
    path::PathBuf,
    ptr,
};
use uds_windows::UnixStream;
use windows_sys::Win32::{
    Foundation::INVALID_HANDLE_VALUE,
    Networking::WinSock::{SIO_AF_UNIX_GETPEERPID, WSAIoctl},
    System::{
        Console::{
            ATTACH_PARENT_PROCESS, AttachConsole, ENABLE_ECHO_INPUT, ENABLE_LINE_INPUT,
            GetConsoleMode, ReadConsoleW, SetConsoleMode, WriteConsoleW,
        },
        Diagnostics::ToolHelp::{
            CreateToolhelp32Snapshot, PROCESSENTRY32W, Process32FirstW, Process32NextW,
            TH32CS_SNAPPROCESS,
        },
        Threading::{OpenProcess, PROCESS_QUERY_LIMITED_INFORMATION, QueryFullProcessImageNameW},
    },
};

pub(super) fn direct_child(stream: &UnixStream, ssh_pid: u32) -> bool {
    let (mut pid, mut size) = (0u32, 0);
    // Trust only the PID reported by Winsock for this connected socket. Keep
    // the peer process handle open throughout identity and ancestry checks.
    unsafe {
        if WSAIoctl(
            stream.as_raw_socket() as _,
            SIO_AF_UNIX_GETPEERPID,
            ptr::null(),
            0,
            ptr::addr_of_mut!(pid).cast(),
            size_of::<u32>() as u32,
            &mut size,
            ptr::null_mut(),
            None,
        ) != 0
            // Some Windows versions return zero bytes transferred on success.
            || pid == 0
        {
            return false;
        }
        let process = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, 0, pid);
        if process.is_null() {
            return false;
        }
        let _process = OwnedHandle::from_raw_handle(process);
        let mut path = vec![0; 32768];
        let mut len = path.len() as u32;
        if QueryFullProcessImageNameW(process, 0, path.as_mut_ptr(), &mut len) == 0 {
            return false;
        }
        let peer = PathBuf::from(std::ffi::OsString::from_wide(&path[..len as usize]));
        if !env::current_exe().is_ok_and(|exe| exe == peer) {
            return false;
        }
        let snapshot = CreateToolhelp32Snapshot(TH32CS_SNAPPROCESS, 0);
        if snapshot == INVALID_HANDLE_VALUE {
            return false;
        }
        let _snapshot = OwnedHandle::from_raw_handle(snapshot);
        let mut entry = PROCESSENTRY32W {
            dwSize: size_of::<PROCESSENTRY32W>() as u32,
            ..Default::default()
        };
        let mut ok = Process32FirstW(snapshot, &mut entry);
        while ok != 0 {
            if entry.th32ProcessID == pid {
                return entry.th32ParentProcessID == ssh_pid;
            }
            ok = Process32NextW(snapshot, &mut entry);
        }
    }
    false
}

pub(super) fn interactive(prompt: &str, mode: &str) -> io::Result<()> {
    // A GUI-subsystem executable may have to attach to ssh.exe's ConPTY.
    // Open the console directly: stdout is reserved for the answer to SSH.
    let open = || fs::OpenOptions::new().write(true).open("CONOUT$");
    let output = open().or_else(|_| {
        unsafe { AttachConsole(ATTACH_PARENT_PROCESS) };
        open()
    })?;
    let text: Vec<_> = prompt.encode_utf16().collect();
    let mut written = 0;
    let write = |s: &[u16], count: &mut u32| unsafe {
        WriteConsoleW(
            output.as_raw_handle(),
            s.as_ptr(),
            s.len() as u32,
            count,
            ptr::null(),
        )
    };
    if write(&text, &mut written) == 0 {
        return Err(io::Error::last_os_error());
    }
    if mode == "none" {
        write(&[13, 10], &mut written);
        return Ok(());
    }
    let input = fs::OpenOptions::new()
        .read(true)
        .write(true)
        .open("CONIN$")?;
    let handle = input.as_raw_handle();
    let mut original = 0;
    let mut buf = [0u16; 1024];
    let mut n = 0;
    // Restore the original echo state even when the user cancels ReadConsoleW.
    unsafe {
        if GetConsoleMode(handle, &mut original) == 0 {
            return Err(io::Error::last_os_error());
        }
        let flags = if mode == "confirm" {
            original
        } else {
            original & !ENABLE_ECHO_INPUT
        };
        if SetConsoleMode(handle, flags | ENABLE_LINE_INPUT) == 0 {
            return Err(io::Error::last_os_error());
        }
        let ok = ReadConsoleW(
            handle,
            buf.as_mut_ptr().cast(),
            buf.len() as u32,
            &mut n,
            ptr::null(),
        );
        let error = io::Error::last_os_error();
        SetConsoleMode(handle, original);
        if ok == 0 {
            return Err(error);
        }
    }
    if mode != "confirm" {
        write(&[13, 10], &mut written);
    }
    let answer = String::from_utf16(&buf[..n as usize]).map_err(io::Error::other)?;
    println!("{}", answer.trim_end_matches(['\r', '\n']));
    Ok(())
}
