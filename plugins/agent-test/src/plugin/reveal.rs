use super::*;

pub(super) fn reveal_supported() -> bool {
    cfg!(any(
        target_os = "windows",
        target_os = "macos",
        target_os = "linux"
    ))
}


/// Windows canonicalize returns a verbatim `\\?\` path that Explorer rejects.
pub(super) fn reveal_display_path(path: &Path) -> PathBuf {
    let text = path.to_string_lossy();
    if let Some(rest) = text.strip_prefix(r"\\?\UNC\") {
        PathBuf::from(format!(r"\\{rest}"))
    } else if let Some(rest) = text.strip_prefix(r"\\?\") {
        PathBuf::from(rest)
    } else {
        path.to_path_buf()
    }
}


#[cfg(target_os = "windows")]
pub(super) fn current_windows_session() -> Option<u32> {
    use windows_sys::Win32::System::RemoteDesktop::ProcessIdToSessionId;
    use windows_sys::Win32::System::Threading::GetCurrentProcessId;
    let mut session = 0_u32;
    let ok = unsafe { ProcessIdToSessionId(GetCurrentProcessId(), &mut session) };
    (ok != 0).then_some(session)
}


#[cfg(target_os = "windows")]
pub(super) fn session_user_sid(session: u32) -> Result<String, String> {
    use windows_sys::Win32::Foundation::{CloseHandle, LocalFree};
    use windows_sys::Win32::Security::Authorization::ConvertSidToStringSidW;
    use windows_sys::Win32::Security::{GetTokenInformation, TokenUser, TOKEN_USER};
    use windows_sys::Win32::System::RemoteDesktop::WTSQueryUserToken;
    unsafe {
        let mut token = std::ptr::null_mut();
        if WTSQueryUserToken(session, &mut token) == 0 {
            return Err(format!(
                "WTSQueryUserToken 失败：{}",
                std::io::Error::last_os_error()
            ));
        }
        let mut needed = 0_u32;
        let _ = GetTokenInformation(token, TokenUser, std::ptr::null_mut(), 0, &mut needed);
        if needed == 0 {
            CloseHandle(token);
            return Err("无法获取用户 SID 长度".to_string());
        }
        let mut buffer = vec![0_u8; needed as usize];
        if GetTokenInformation(
            token,
            TokenUser,
            buffer.as_mut_ptr() as *mut std::ffi::c_void,
            needed,
            &mut needed,
        ) == 0
        {
            let error = std::io::Error::last_os_error();
            CloseHandle(token);
            return Err(format!("GetTokenInformation 失败：{error}"));
        }
        CloseHandle(token);
        let user = std::ptr::read_unaligned(buffer.as_ptr() as *const TOKEN_USER);
        let mut text: *mut u16 = std::ptr::null_mut();
        if ConvertSidToStringSidW(user.User.Sid, &mut text) == 0 {
            return Err(format!(
                "ConvertSidToStringSidW 失败：{}",
                std::io::Error::last_os_error()
            ));
        }
        let length = (0..).take_while(|index| *text.add(*index) != 0).count();
        let sid = String::from_utf16_lossy(std::slice::from_raw_parts(text, length));
        LocalFree(text as _);
        Ok(sid)
    }
}


#[cfg(target_os = "windows")]
pub(super) fn xml_escape(value: &str) -> String {
    value
        .replace('&', "&amp;")
        .replace('<', "&lt;")
        .replace('>', "&gt;")
        .replace('"', "&quot;")
}


#[cfg(target_os = "windows")]
#[cfg(target_os = "windows")]
pub(super) fn reveal_powershell_script(path: &Path) -> String {
    let is_file = path.is_file();
    let target = if is_file {
        path.parent().unwrap_or(path).to_path_buf()
    } else {
        path.to_path_buf()
    };
    let target_text = target.display().to_string().replace('\'', "''");
    let file_text = path.display().to_string().replace('\'', "''");
    let is_file_literal = if is_file { "$true" } else { "$false" };
    format!(
        "$ErrorActionPreference = 'SilentlyContinue'\n\
$target = '{target_text}'\n\
$isFile = {is_file_literal}\n\
$filePath = '{file_text}'\n\
$shell = New-Object -ComObject Shell.Application\n\
$found = $null\n\
foreach ($w in $shell.Windows()) {{\n\
  try {{\n\
    $uri = $w.LocationURL\n\
    if ($uri) {{\n\
      $p = ([System.Uri]$uri).LocalPath\n\
      if ($p -and ([IO.Path]::GetFullPath($p).TrimEnd('\\') -ieq [IO.Path]::GetFullPath($target).TrimEnd('\\'))) {{ $found = $w; break }}\n\
    }}\n\
  }} catch {{}}\n\
}}\n\
if ($found) {{\n\
  try {{ $found.Visible = $true }} catch {{}}\n\
  try {{\n\
    Add-Type -TypeDefinition 'using System; using System.Threading; using System.Runtime.InteropServices; public static class SvcdForeground {{ [DllImport(\"user32.dll\")] public static extern bool SetForegroundWindow(IntPtr hWnd); [DllImport(\"user32.dll\")] public static extern bool SetWindowPos(IntPtr hWnd, IntPtr hWndInsertAfter, int X, int Y, int cx, int cy, uint uFlags); [DllImport(\"user32.dll\")] public static extern bool ShowWindow(IntPtr hWnd, int nCmdShow); [DllImport(\"user32.dll\")] public static extern bool BringWindowToTop(IntPtr hWnd); [DllImport(\"user32.dll\")] public static extern void keybd_event(byte bVk, byte bScan, uint dwFlags, UIntPtr dwExtraInfo); [DllImport(\"user32.dll\")] public static extern void SwitchToThisWindow(IntPtr hWnd, bool fAltTab); [DllImport(\"user32.dll\")] public static extern uint GetWindowThreadProcessId(IntPtr hWnd, out uint lpdwProcessId); [DllImport(\"user32.dll\")] public static extern bool AttachThreadInput(uint idAttach, uint idAttachTo, bool fAttach); [DllImport(\"kernel32.dll\")] public static extern uint GetCurrentThreadId(); [DllImport(\"user32.dll\")] public static extern IntPtr GetForegroundWindow(); public static void Force(IntPtr h) {{ uint pid; uint fgThread = GetWindowThreadProcessId(GetForegroundWindow(), out pid); uint cur = GetCurrentThreadId(); AttachThreadInput(cur, fgThread, true); keybd_event(0x12, 0, 0, UIntPtr.Zero); keybd_event(0x12, 0, 2, UIntPtr.Zero); ShowWindow(h, 9); SetWindowPos(h, new IntPtr(-1), 0, 0, 0, 0, 0x0043); BringWindowToTop(h); SetForegroundWindow(h); SwitchToThisWindow(h, true); Thread.Sleep(500); SetWindowPos(h, new IntPtr(-2), 0, 0, 0, 0, 0x0043); AttachThreadInput(cur, fgThread, false); }} }}'\n\
    $h = [IntPtr]$found.HWND\n\
    [SvcdForeground]::Force($h)\n\
  }} catch {{}}\n\
}} else {{\n\
  if ($isFile) {{ Start-Process explorer.exe -ArgumentList \"/select,`\"$filePath`\"\" -WindowStyle Normal }}\n\
  else {{ Start-Process explorer.exe -ArgumentList \"/separate,`\"$target`\"\" -WindowStyle Normal }}\n\
}}\n"
    )
}


#[cfg(target_os = "windows")]
pub(super) fn reveal_powershell_command(path: &Path) -> (PathBuf, String) {
    let root = std::env::var_os("SystemRoot")
        .map(PathBuf::from)
        .unwrap_or_else(|| PathBuf::from(r"C:\Windows"));
    let powershell = root
        .join("System32")
        .join("WindowsPowerShell")
        .join("v1.0")
        .join("powershell.exe");
    let script = reveal_powershell_script(path);
    let bytes: Vec<u8> = script
        .encode_utf16()
        .flat_map(|unit| unit.to_le_bytes())
        .collect();
    let encoded = base64::engine::general_purpose::STANDARD.encode(bytes);
    (
        powershell,
        format!(
            "-NoProfile -NonInteractive -WindowStyle Hidden -ExecutionPolicy Bypass -EncodedCommand {encoded}"
        ),
    )
}


#[cfg(target_os = "windows")]
pub(super) fn reveal_via_scheduled_task(path: &Path, session: u32, temp_dir: &Path) -> Result<(), String> {
    use std::os::windows::process::CommandExt;
    const CREATE_NO_WINDOW: u32 = 0x0800_0000;
    let sid = session_user_sid(session)?;
    std::fs::create_dir_all(temp_dir)
        .map_err(|error| format!("创建隐藏启动临时目录失败：{error}"))?;
    let root = std::env::var_os("SystemRoot")
        .map(PathBuf::from)
        .unwrap_or_else(|| PathBuf::from(r"C:\Windows"));
    let powershell = root
        .join("System32")
        .join("WindowsPowerShell")
        .join("v1.0")
        .join("powershell.exe");
    let wscript = root.join("System32").join("wscript.exe");
    let stamp = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_millis();
    let task_name = format!("svcd-reveal-{stamp}");
    let xml_path = temp_dir.join(format!("svcd-reveal-{stamp}.xml"));
    let vbs_path = temp_dir.join(format!("svcd-reveal-{stamp}.vbs"));
    let ps1_path = temp_dir.join(format!("svcd-reveal-{stamp}.ps1"));
    let script = reveal_powershell_script(path);
    let mut ps1_bytes = Vec::with_capacity(script.len() * 2 + 2);
    ps1_bytes.extend_from_slice(&[0xff, 0xfe]);
    for unit in script.encode_utf16() {
        ps1_bytes.extend_from_slice(&unit.to_le_bytes());
    }
    std::fs::write(&ps1_path, ps1_bytes)
        .map_err(|error| format!("写入隐藏启动脚本失败：{error}"))?;
    let command_line = format!(
        "\"{}\" -NoProfile -NonInteractive -WindowStyle Hidden -ExecutionPolicy Bypass -File \"{}\"",
        powershell.display(),
        ps1_path.display()
    )
    .replace('"', "\"\"");
    let vbs = format!(
        "Set shell = CreateObject(\"WScript.Shell\")\r\nshell.Run \"{command_line}\", 0, False\r\n"
    );
    let mut vbs_bytes = Vec::with_capacity(vbs.len() * 2 + 2);
    vbs_bytes.extend_from_slice(&[0xff, 0xfe]);
    for unit in vbs.encode_utf16() {
        vbs_bytes.extend_from_slice(&unit.to_le_bytes());
    }
    std::fs::write(&vbs_path, vbs_bytes)
        .map_err(|error| format!("写入隐藏启动脚本失败：{error}"))?;
    let arguments = format!("//B //Nologo \"{}\"", vbs_path.display());
    let xml = format!(
        "<?xml version=\"1.0\" encoding=\"UTF-16\"?>\r\n<Task version=\"1.2\" xmlns=\"http://schemas.microsoft.com/windows/2004/02/mit/task\">\r\n  <RegistrationInfo><Author>svcd</Author></RegistrationInfo>\r\n  <Triggers />\r\n  <Principals><Principal id=\"Author\"><UserId>{sid}</UserId><LogonType>InteractiveToken</LogonType><RunLevel>LeastPrivilege</RunLevel></Principal></Principals>\r\n  <Settings><Enabled>true</Enabled><AllowStartOnDemand>true</AllowStartOnDemand><MultipleInstancesPolicy>IgnoreNew</MultipleInstancesPolicy></Settings>\r\n  <Actions Context=\"Author\"><Exec><Command>{command}</Command><Arguments>{arguments}</Arguments></Exec></Actions>\r\n</Task>",
        sid = xml_escape(&sid),
        command = xml_escape(&wscript.display().to_string()),
        arguments = xml_escape(&arguments),
    );
    let mut bytes = Vec::with_capacity(xml.len() * 2 + 2);
    bytes.extend_from_slice(&[0xff, 0xfe]);
    for unit in xml.encode_utf16() {
        bytes.extend_from_slice(&unit.to_le_bytes());
    }
    std::fs::write(&xml_path, bytes).map_err(|error| format!("写入任务 XML 失败：{error}"))?;
    let cleanup = |delete_task: bool| {
        if delete_task {
            let _ = std::process::Command::new("schtasks.exe")
                .args(["/Delete", "/TN", &task_name, "/F"])
                .creation_flags(CREATE_NO_WINDOW)
                .output();
        }
        let _ = std::fs::remove_file(&xml_path);
        let _ = std::fs::remove_file(&vbs_path);
        let _ = std::fs::remove_file(&ps1_path);
    };
    let create = std::process::Command::new("schtasks.exe")
        .args([
            "/Create",
            "/TN",
            &task_name,
            "/XML",
            &xml_path.to_string_lossy(),
            "/F",
        ])
        .creation_flags(CREATE_NO_WINDOW)
        .output()
        .map_err(|error| format!("执行 schtasks /Create 失败：{error}"))?;
    if !create.status.success() {
        cleanup(false);
        return Err(format!(
            "schtasks /Create 失败：{}",
            String::from_utf8_lossy(&create.stderr).trim()
        ));
    }
    let run = std::process::Command::new("schtasks.exe")
        .args(["/Run", "/TN", &task_name])
        .creation_flags(CREATE_NO_WINDOW)
        .output()
        .map_err(|error| {
            cleanup(true);
            format!("执行 schtasks /Run 失败：{error}")
        })?;
    if !run.status.success() {
        cleanup(true);
        return Err(format!(
            "schtasks /Run 失败：{}",
            String::from_utf8_lossy(&run.stderr).trim()
        ));
    }
    let _ = std::fs::remove_file(&xml_path);
    let cleanup_task = task_name.clone();
    let cleanup_vbs = vbs_path.clone();
    let cleanup_ps1 = ps1_path.clone();
    std::thread::spawn(move || {
        std::thread::sleep(std::time::Duration::from_millis(3000));
        let _ = std::process::Command::new("schtasks.exe")
            .args(["/Delete", "/TN", &cleanup_task, "/F"])
            .creation_flags(CREATE_NO_WINDOW)
            .output();
        let _ = std::fs::remove_file(&cleanup_vbs);
        let _ = std::fs::remove_file(&cleanup_ps1);
    });
    Ok(())
}


/// 把 explorer 启动到当前登录用户的交互桌面。
///
/// svcd 以 Windows 服务（LocalSystem）运行时插件进程位于 Session 0；
/// 直接在 Session 0 启动 explorer.exe 不会出现在用户桌面。这里通过活动
/// 控制台会话的用户令牌 CreateProcessAsUserW，在 `winsta0\default` 启动。
#[cfg(target_os = "windows")]
pub(super) fn reveal_in_interactive_session(path: &Path, temp_dir: &Path) -> Result<(), String> {
    use windows_sys::Win32::System::RemoteDesktop::WTSGetActiveConsoleSessionId;
    let session = unsafe { WTSGetActiveConsoleSessionId() };
    if session == 0 || session == u32::MAX {
        return Err("没有活动控制台会话，无法找到交互桌面".to_string());
    }
    reveal_via_scheduled_task(path, session, temp_dir)
}


pub(super) fn reveal_in_file_manager(path: &Path, _temp_dir: &Path) -> Result<(), String> {
    #[cfg(target_os = "windows")]
    {
        let path = reveal_display_path(path);
        if current_windows_session() == Some(0) {
            return reveal_in_interactive_session(&path, _temp_dir);
        }
        use std::os::windows::process::CommandExt;
        const CREATE_NO_WINDOW: u32 = 0x0800_0000;
        let (command, arguments) = reveal_powershell_command(&path);
        std::process::Command::new(command)
            .args(arguments.split_whitespace())
            .creation_flags(CREATE_NO_WINDOW)
            .spawn()
            .map_err(|error| format!("打开资源管理器失败：{error}"))?;
        Ok(())
    }
    #[cfg(target_os = "macos")]
    {
        std::process::Command::new("open")
            .arg("-R")
            .arg(path)
            .spawn()
            .map_err(|error| format!("打开 Finder 失败：{error}"))?;
        Ok(())
    }
    #[cfg(all(unix, not(target_os = "macos")))]
    {
        let directory = if path.is_dir() {
            path
        } else {
            path.parent().unwrap_or(path)
        };
        std::process::Command::new("xdg-open")
            .arg(directory)
            .spawn()
            .map_err(|error| format!("打开文件管理器失败：{error}"))?;
        Ok(())
    }
    #[cfg(not(any(
        target_os = "windows",
        target_os = "macos",
        all(unix, not(target_os = "macos"))
    )))]
    {
        let _ = path;
        Err("当前平台不支持在资源管理器中定位文件".to_string())
    }
}
