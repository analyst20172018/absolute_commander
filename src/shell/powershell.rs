use super::{invalid, wide};
use std::ffi::{OsStr, OsString};
use std::io;
use std::os::windows::ffi::{OsStrExt, OsStringExt};
use std::os::windows::io::{FromRawHandle, OwnedHandle};
use std::path::{Path, PathBuf};
use std::ptr::{null, null_mut};
use windows_sys::Win32::Foundation::CloseHandle;
use windows_sys::Win32::System::SystemInformation::GetSystemDirectoryW;
use windows_sys::Win32::System::Threading::{
    CREATE_NEW_CONSOLE, CreateProcessW, PROCESS_INFORMATION, STARTUPINFOW,
};

pub fn run_powershell(folder: &Path, command: &OsStr) -> io::Result<()> {
    spawn_powershell(folder, command, CREATE_NEW_CONSOLE).map(drop)
}

fn system_powershell() -> io::Result<PathBuf> {
    let capacity = unsafe { GetSystemDirectoryW(null_mut(), 0) };
    if capacity == 0 {
        return Err(io::Error::last_os_error());
    }
    let mut buffer = vec![0; capacity as usize];
    let len = unsafe { GetSystemDirectoryW(buffer.as_mut_ptr(), capacity) };
    if len == 0 || len >= capacity {
        return Err(io::Error::last_os_error());
    }
    let system = PathBuf::from(OsString::from_wide(&buffer[..len as usize]));
    Ok(system.join(r"WindowsPowerShell\v1.0\powershell.exe"))
}

/// Quote one PowerShell string literal, including the smart apostrophes its parser recognizes.
pub fn powershell_literal(value: &OsStr) -> OsString {
    const APOSTROPHE: u16 = b'\'' as u16;
    let mut literal = vec![APOSTROPHE];
    for unit in value.encode_wide() {
        if matches!(unit, APOSTROPHE | 0x2018..=0x201b) {
            literal.push(unit);
        }
        literal.push(unit);
    }
    literal.push(APOSTROPHE);
    OsString::from_wide(&literal)
}

fn command_line(folder: &Path, command: &OsStr) -> io::Result<Vec<u16>> {
    const SLASH: u16 = b'\\' as u16;
    const QUOTE: u16 = b'"' as u16;
    // Windows PowerShell can start in its install folder if the inherited
    // directory contains brackets. Set its location literally after profiles load.
    let mut startup_script =
        OsString::from(r"Microsoft.PowerShell.Management\Set-Location -LiteralPath ");
    startup_script.push(powershell_literal(folder.as_os_str()));
    startup_script
        .push(r" -ErrorAction Stop; Microsoft.PowerShell.Utility\Invoke-Expression -Command ");
    startup_script.push(powershell_literal(command));

    let mut line: Vec<u16> = "powershell.exe -NoExit -Command \""
        .encode_utf16()
        .collect();
    // Keep the entire script in one Windows argv entry. A quote needs an escape,
    // and backslashes immediately before any quote (including the end) double.
    let mut slashes = 0;
    for unit in startup_script.encode_wide() {
        if unit == 0 {
            return Err(invalid("The command contains a null character."));
        }
        if unit == QUOTE {
            line.extend(std::iter::repeat_n(SLASH, slashes + 1));
        }
        line.push(unit);
        slashes = if unit == SLASH { slashes + 1 } else { 0 };
    }
    line.extend(std::iter::repeat_n(SLASH, slashes));
    line.extend([QUOTE, 0]);
    if line.len() > 32767 {
        return Err(invalid(
            "The command exceeds the Windows command-line length limit.",
        ));
    }
    Ok(line)
}

fn spawn_powershell(folder: &Path, command: &OsStr, flags: u32) -> io::Result<OwnedHandle> {
    let executable = wide(system_powershell()?.as_os_str());
    let mut arguments = command_line(folder, command)?;
    let directory = wide(folder.as_os_str());
    let startup = STARTUPINFOW {
        cb: size_of::<STARTUPINFOW>() as u32,
        ..Default::default()
    };
    let mut process = PROCESS_INFORMATION::default();
    // Let Windows connect all three standard handles to the new console, even
    // if Commander itself was started with redirected input or output.
    unsafe {
        if CreateProcessW(
            executable.as_ptr(),
            arguments.as_mut_ptr(),
            null(),
            null(),
            0,
            flags,
            null(),
            directory.as_ptr(),
            &startup,
            &mut process,
        ) == 0
        {
            return Err(io::Error::last_os_error());
        }
        CloseHandle(process.hThread);
        Ok(OwnedHandle::from_raw_handle(process.hProcess))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::shell::tests::Fixture;
    use std::os::windows::io::AsRawHandle;
    use windows_sys::Win32::Foundation::WAIT_OBJECT_0;
    use windows_sys::Win32::System::Threading::{
        CREATE_NO_WINDOW, TerminateProcess, WaitForSingleObject,
    };

    #[test]
    fn quotes_native_filename_units_losslessly() {
        let value = OsString::from_wide(&[0xd800, 0x2019]);
        let literal: Vec<_> = powershell_literal(&value).encode_wide().collect();
        assert_eq!(literal, [0x27, 0xd800, 0x2019, 0x2019, 0x27]);
    }

    #[test]
    fn reports_an_oversize_command() {
        let too_long = "x".repeat(32767);
        assert_eq!(
            command_line(Path::new(r"C:\"), OsStr::new(&too_long))
                .unwrap_err()
                .kind(),
            io::ErrorKind::InvalidInput,
        );
    }

    #[test]
    fn executes_the_script_verbatim_in_the_pane_folder() {
        let fixture = Fixture::new();
        let folder = fixture.0.join("O'Brien & [notes] 東京");
        std::fs::create_dir(&folder).unwrap();
        let script = r#"#requires -Version 5
using namespace System.IO
param($punctuation = "‘’‚‛")
$text = 'O''Brien & "東京" | \\"tail $value' | ForEach-Object { $_ }
[File]::WriteAllText((Join-Path $PWD 'result.txt'), "$($PWD.Path)~$text~$punctuation")
exit"#;
        let child = spawn_powershell(&folder, OsStr::new(script), CREATE_NO_WINDOW).unwrap();
        let result = unsafe { WaitForSingleObject(child.as_raw_handle(), 30000) };
        if result != WAIT_OBJECT_0 {
            unsafe { TerminateProcess(child.as_raw_handle(), 1) };
            panic!("Windows PowerShell did not finish the test command.");
        }
        assert_eq!(
            std::fs::read_to_string(folder.join("result.txt")).unwrap(),
            format!(
                r#"{}~O'Brien & "東京" | \\"tail $value~‘’‚‛"#,
                folder.display()
            ),
        );
    }

    #[test]
    fn reports_an_unavailable_working_folder() {
        let fixture = Fixture::new();
        assert!(
            spawn_powershell(
                &fixture.0.join("unavailable"),
                OsStr::new("exit"),
                CREATE_NO_WINDOW
            )
            .is_err()
        );
    }
}
