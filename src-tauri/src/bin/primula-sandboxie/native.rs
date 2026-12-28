//! Native Sandboxie inspection. This runs only inside the helper process, so
//! SbieDll.dll is never loaded into Primula itself.

use std::ffi::{OsStr, c_void};
use std::os::windows::ffi::OsStrExt;
use std::path::{Path, PathBuf};
use std::ptr::null_mut;
use std::sync::Mutex;

use crate::protocol::SandboxedProcess;

type Handle = *mut c_void;
type QueryProcess =
    unsafe extern "C" fn(Handle, u32, *mut u16, *mut u16, *mut u16, *mut u32, *mut u64) -> i32;
type QueryPath =
    unsafe extern "C" fn(Handle, *mut u16, *mut u16, *mut u16, *mut u32, *mut u32, *mut u32) -> i32;
type QueryBoxPath = unsafe extern "C" fn(
    *const u16,
    *mut u16,
    *mut u16,
    *mut u16,
    *mut u32,
    *mut u32,
    *mut u32,
) -> i32;

#[link(name = "kernel32")]
unsafe extern "system" {
    fn LoadLibraryExW(name: *const u16, file: Handle, flags: u32) -> Handle;
    fn GetProcAddress(module: Handle, name: *const u8) -> *mut c_void;
    fn OpenProcess(access: u32, inherit: i32, pid: u32) -> Handle;
    fn CloseHandle(handle: Handle) -> i32;
    fn GetCurrentProcess() -> Handle;
    fn WaitForSingleObject(handle: Handle, milliseconds: u32) -> u32;
    fn GetProcessTimes(
        process: Handle,
        creation: *mut u64,
        exit: *mut u64,
        kernel: *mut u64,
        user: *mut u64,
    ) -> i32;
    fn QueryFullProcessImageNameW(
        process: Handle,
        flags: u32,
        name: *mut u16,
        size: *mut u32,
    ) -> i32;
    fn QueryDosDeviceW(name: *const u16, target: *mut u16, size: u32) -> u32;
    fn CompareStringOrdinal(
        a: *const u16,
        alen: i32,
        b: *const u16,
        blen: i32,
        ignore_case: i32,
    ) -> i32;
    fn LocalFree(mem: Handle) -> Handle;
}

#[link(name = "advapi32")]
unsafe extern "system" {
    fn RegGetValueW(
        key: Handle,
        subkey: *const u16,
        value: *const u16,
        flags: u32,
        kind: *mut u32,
        data: *mut c_void,
        size: *mut u32,
    ) -> i32;
    fn OpenProcessToken(process: Handle, access: u32, token: *mut Handle) -> i32;
    fn GetTokenInformation(
        token: Handle,
        class: u32,
        data: *mut c_void,
        size: u32,
        needed: *mut u32,
    ) -> i32;
    fn ConvertSidToStringSidW(sid: *const c_void, string: *mut *mut u16) -> i32;
}

#[link(name = "userenv")]
unsafe extern "system" {
    fn GetUserProfileDirectoryW(token: Handle, path: *mut u16, size: *mut u32) -> i32;
}

#[repr(C)]
struct Guid {
    d1: u32,
    d2: u16,
    d3: u16,
    d4: [u8; 8],
}
#[link(name = "shell32")]
unsafe extern "system" {
    fn SHGetKnownFolderPath(id: *const Guid, flags: u32, token: Handle, path: *mut *mut u16)
    -> i32;
}
#[link(name = "ole32")]
unsafe extern "system" {
    fn CoTaskMemFree(mem: *const c_void);
}

const PROGRAM_DATA: Guid = Guid {
    d1: 0x62ab5d82,
    d2: 0xfdc1,
    d3: 0x4dc3,
    d4: [0xa9, 0xdd, 0x07, 0x0d, 0x1d, 0x49, 0x5d, 0x97],
};
const PUBLIC: Guid = Guid {
    d1: 0xdfdf76a2,
    d2: 0xc82a,
    d3: 0x4d63,
    d4: [0x90, 0x6a, 0x56, 0x44, 0xac, 0x45, 0x73, 0x85],
};
const INVALID_CID: i32 = 0xc000000b_u32 as i32;

struct OwnedHandle(Handle);
impl Drop for OwnedHandle {
    fn drop(&mut self) {
        unsafe {
            CloseHandle(self.0);
        }
    }
}
// All Sandboxie API calls are serialized.
static SBIE_API_LOCK: Mutex<()> = Mutex::new(());

pub(crate) struct Sandboxie {
    query_process: QueryProcess,
    query_path: QueryPath,
    query_box_path: QueryBoxPath,
    install_dir: PathBuf,
}

fn win_error(context: &str) -> String {
    format!("{context}: {}", std::io::Error::last_os_error())
}
fn wide(s: &OsStr) -> Result<Vec<u16>, String> {
    let mut w: Vec<_> = s.encode_wide().collect();
    if w.contains(&0) {
        return Err("path contains NUL".into());
    }
    w.push(0);
    Ok(w)
}
fn from_wide(w: &[u16]) -> Result<String, String> {
    let end = w
        .iter()
        .position(|c| *c == 0)
        .ok_or("unterminated Windows string")?;
    String::from_utf16(&w[..end]).map_err(|_| "invalid UTF-16 in Windows path".into())
}
fn eq(a: &str, b: &str) -> bool {
    let a: Vec<_> = a.encode_utf16().collect();
    let b: Vec<_> = b.encode_utf16().collect();
    unsafe { CompareStringOrdinal(a.as_ptr(), a.len() as i32, b.as_ptr(), b.len() as i32, 1) == 2 }
}
fn suffix<'a>(path: &'a str, prefix: &str) -> Option<&'a str> {
    let mut end = 0;
    let mut p = prefix.split('\\').peekable();
    let mut s = path.split('\\');
    while let Some(part) = p.next() {
        let value = s.next()?;
        if !eq(value, part) {
            return None;
        }
        end += value.len();
        if p.peek().is_some() {
            end += 1;
        }
    }
    Some(&path[end..])
}
fn status(name: &str, value: i32) -> String {
    format!("{name} failed: NTSTATUS 0x{:08X}", value as u32)
}

fn service_directory() -> Result<PathBuf, String> {
    let key = wide(OsStr::new("SYSTEM\\CurrentControlSet\\Services\\SbieSvc"))?;
    let value = wide(OsStr::new("ImagePath"))?;
    let mut size = 0;
    let root = 0x80000002_u32 as i32 as isize as Handle;
    let result = unsafe {
        RegGetValueW(
            root,
            key.as_ptr(),
            value.as_ptr(),
            0x00000006,
            null_mut(),
            null_mut(),
            &mut size,
        )
    };
    if result != 0 {
        return Err(format!("SbieSvc ImagePath: Windows error {result}"));
    }
    if size == 0 || size > 65536 || size % 2 != 0 {
        return Err("invalid SbieSvc ImagePath size".into());
    }
    let mut buf = vec![0u16; size as usize / 2 + 1];
    let result = unsafe {
        RegGetValueW(
            root,
            key.as_ptr(),
            value.as_ptr(),
            0x00000006,
            null_mut(),
            buf.as_mut_ptr().cast(),
            &mut size,
        )
    };
    if result != 0 {
        return Err(format!("SbieSvc ImagePath: Windows error {result}"));
    }
    let command = from_wide(&buf)?;
    let path = parse_service_path(&command)?;
    let p = Path::new(&path);
    if !p.is_absolute()
        || !p
            .file_name()
            .and_then(OsStr::to_str)
            .is_some_and(|x| eq(x, "SbieSvc.exe"))
    {
        return Err("SbieSvc ImagePath is not an absolute SbieSvc.exe path".into());
    }
    Ok(p.parent()
        .ok_or("SbieSvc executable has no directory")?
        .to_owned())
}

fn parse_service_path(command: &str) -> Result<String, String> {
    let s = command.trim();
    if let Some(s) = s.strip_prefix('"') {
        let end = s.find('"').ok_or("unterminated service executable quote")?;
        if !s[end + 1..].trim().is_empty() {
            return Err("SbieSvc ImagePath has unsupported arguments".into());
        }
        Ok(s[..end].to_owned())
    } else {
        // An unquoted path containing spaces has ambiguous Windows service parsing.
        if s.contains(char::is_whitespace) || s.contains('"') {
            return Err("ambiguous SbieSvc ImagePath".into());
        }
        Ok(s.to_owned())
    }
}

fn child_file(dir: &Path, name: &str) -> Result<PathBuf, String> {
    let path = dir
        .join(name)
        .canonicalize()
        .map_err(|e| format!("{name}: {e}"))?;
    if path.parent() != Some(dir) || !path.is_file() {
        return Err(format!("{name} is not a file in the install directory"));
    }
    Ok(path)
}

// The library is never freed: SbieDll does not release its TLS slot on unload,
// and the helper process exits after a single request anyway.
fn load_api(dll: &Path) -> Result<(QueryProcess, QueryPath, QueryBoxPath), String> {
    let library = unsafe {
        LoadLibraryExW(
            wide(dll.as_os_str())?.as_ptr(),
            null_mut(),
            0x00000100 | 0x00000800,
        )
    };
    if library.is_null() {
        return Err(win_error("loading SbieDll.dll"));
    }
    unsafe {
        let proc = GetProcAddress(library, c"SbieApi_QueryProcessEx2".as_ptr().cast());
        let path = GetProcAddress(library, c"SbieApi_QueryProcessPath".as_ptr().cast());
        let box_path = GetProcAddress(library, c"SbieApi_QueryBoxPath".as_ptr().cast());
        if proc.is_null() || path.is_null() || box_path.is_null() {
            Err("SbieDll.dll lacks required query exports".to_owned())
        } else {
            Ok((
                std::mem::transmute::<*mut c_void, QueryProcess>(proc),
                std::mem::transmute::<*mut c_void, QueryPath>(path),
                std::mem::transmute::<*mut c_void, QueryBoxPath>(box_path),
            ))
        }
    }
}

impl Sandboxie {
    pub(crate) fn connect(install_dir: Option<&str>) -> Result<Self, String> {
        let dir = match install_dir {
            Some(s) => PathBuf::from(s),
            None => service_directory()?,
        };
        if !dir.is_absolute() {
            return Err("Sandboxie install directory must be absolute".into());
        }
        let dir = dir
            .canonicalize()
            .map_err(|e| format!("Sandboxie install directory: {e}"))?;
        if !dir.is_dir() {
            return Err("Sandboxie install path is not a directory".into());
        }
        child_file(&dir, "Start.exe")?;
        let dll_dir = if cfg!(target_pointer_width = "32") && dir.join("32").is_dir() {
            let d = dir.join("32").canonicalize().map_err(|e| e.to_string())?;
            if d.parent() != Some(dir.as_path()) {
                return Err("Sandboxie 32-bit directory escapes install directory".into());
            }
            d
        } else {
            dir.clone()
        };
        let dll = child_file(&dll_dir, "SbieDll.dll")?;
        let (query_process, query_path, query_box_path) = load_api(&dll)?;
        Ok(Self {
            query_process,
            query_path,
            query_box_path,
            install_dir: dir,
        })
    }

    pub(crate) fn start_exe(&self) -> Result<PathBuf, String> {
        child_file(&self.install_dir, "Start.exe")
    }

    /// The folder of a box's files, as Sandboxie's settings place it, whether or not it exists.
    pub(crate) fn box_path(&self, box_name: &str) -> Result<String, String> {
        // Sandboxie reads the name from a buffer of 34 characters, terminated within it.
        let mut name = [0u16; 34];
        let encoded: Vec<u16> = box_name.encode_utf16().collect();
        if encoded.is_empty() || encoded.len() >= name.len() || encoded.contains(&0) {
            return Err("invalid box name".into());
        }
        name[..encoded.len()].copy_from_slice(&encoded);
        let _api_lock = SBIE_API_LOCK
            .lock()
            .map_err(|_| "Sandboxie API lock poisoned")?;
        let mut path = vec![0u16; 32767];
        let mut bytes = (path.len() * 2) as u32;
        let result = unsafe {
            (self.query_box_path)(
                name.as_ptr(),
                path.as_mut_ptr(),
                null_mut(),
                null_mut(),
                &mut bytes,
                null_mut(),
                null_mut(),
            )
        };
        if result < 0 {
            return Err(status("SbieApi_QueryBoxPath", result));
        }
        normalize_path(&from_wide(&path)?)
    }

    pub(crate) fn inspect_process(
        &self,
        pid: u32,
        exe_path: &str,
    ) -> Result<Option<SandboxedProcess>, String> {
        if pid == 0 {
            return Err("invalid process ID".into());
        }
        let handle = unsafe { OpenProcess(0x1000 | 0x00100000, 0, pid) };
        if handle.is_null() {
            return Err(win_error("OpenProcess"));
        }
        let process = OwnedHandle(handle);
        ensure_alive(&process)?;
        let mut creation = 0;
        let (mut exit, mut kernel, mut user) = (0, 0, 0);
        if unsafe { GetProcessTimes(process.0, &mut creation, &mut exit, &mut kernel, &mut user) }
            == 0
        {
            return Err(win_error("GetProcessTimes"));
        }
        let mut image = vec![0u16; 32768];
        let mut len = image.len() as u32;
        if unsafe { QueryFullProcessImageNameW(process.0, 0, image.as_mut_ptr(), &mut len) } == 0 {
            return Err(win_error("QueryFullProcessImageNameW"));
        }
        let actual = normalize_path(
            &String::from_utf16(&image[..len as usize])
                .map_err(|_| "invalid process image UTF-16")?,
        )?;
        let supplied = normalize_path(exe_path)?;
        if !eq(&actual, &supplied) {
            return Err("executable path does not match the live process".into());
        }

        let _api_lock = SBIE_API_LOCK
            .lock()
            .map_err(|_| "Sandboxie API lock poisoned")?;
        let mut box_name = [0u16; 34];
        let mut sid = [0u16; 96];
        let mut created = 0;
        let result = unsafe {
            (self.query_process)(
                pid as usize as Handle,
                0,
                box_name.as_mut_ptr(),
                null_mut(),
                sid.as_mut_ptr(),
                null_mut(),
                &mut created,
            )
        };
        if result == INVALID_CID {
            ensure_alive(&process)?;
            return Ok(None);
        }
        if result < 0 {
            return Err(status("SbieApi_QueryProcessEx2", result));
        }
        if created != creation {
            return Err("process ID was reused during Sandboxie inspection".into());
        }
        let name = from_wide(&box_name)?;
        let owner = from_wide(&sid)?;
        if name.is_empty() || owner.is_empty() {
            return Err("Sandboxie returned an empty box name or SID".into());
        }
        let mut root = vec![0u16; 32767];
        let mut bytes = (root.len() * 2) as u32;
        let result = unsafe {
            (self.query_path)(
                pid as usize as Handle,
                root.as_mut_ptr(),
                null_mut(),
                null_mut(),
                &mut bytes,
                null_mut(),
                null_mut(),
            )
        };
        if result < 0 {
            return Err(status("SbieApi_QueryProcessPath", result));
        }
        let root = normalize_path(&from_wide(&root)?)?;
        let relative = suffix(&actual, root.trim_end_matches('\\'));
        let virtual_path = if let Some(relative) = relative {
            if !relative.starts_with('\\') {
                return Err("executable equals Sandboxie root".into());
            }
            map_virtual(relative, || profile_paths(&process, &owner))?
        } else {
            actual
        };
        // The driver query is PID-based, so check the same process identity again.
        let mut again = 0;
        let result = unsafe {
            (self.query_process)(
                pid as usize as Handle,
                0,
                null_mut(),
                null_mut(),
                null_mut(),
                null_mut(),
                &mut again,
            )
        };
        if result < 0 {
            return Err(status("rechecking Sandboxie process", result));
        }
        ensure_alive(&process)?;
        if again != creation {
            return Err("process ID was reused during Sandboxie inspection".into());
        }
        Ok(Some(SandboxedProcess {
            box_name: name,
            virtual_executable_path: virtual_path,
        }))
    }
}

fn ensure_alive(process: &OwnedHandle) -> Result<(), String> {
    match unsafe { WaitForSingleObject(process.0, 0) } {
        0x102 => Ok(()),
        0 => Err("process exited during Sandboxie inspection".into()),
        _ => Err(win_error("checking process lifetime")),
    }
}

fn normalize_path(path: &str) -> Result<String, String> {
    if path.contains('\0') || path.contains('/') {
        return Err("invalid Windows path".into());
    }
    let mut p = path.to_owned();
    if p.get(..8)
        .is_some_and(|x| eq(x, "\\\\?\\UNC\\") || eq(x, "\\??\\UNC\\"))
    {
        p = format!("\\\\{}", &p[8..]);
    } else if p.starts_with("\\\\?\\") || p.starts_with("\\??\\") {
        p = p[4..].to_owned();
    }
    if let Some(network) = normalize_network_device(&p)? {
        p = network;
    } else if p.starts_with('\\') && !p.starts_with("\\\\") {
        let mut best: Option<(usize, String)> = None;
        for letter in b'A'..=b'Z' {
            let drive = format!("{}:", letter as char);
            let mut buf = vec![0u16; 32768];
            let n = unsafe {
                QueryDosDeviceW(
                    wide(OsStr::new(&drive))?.as_ptr(),
                    buf.as_mut_ptr(),
                    buf.len() as u32,
                )
            };
            if n == 0 {
                continue;
            }
            let device = from_wide(&buf)?;
            if let Some(rest) = suffix(&p, &device)
                && (rest.is_empty() || rest.starts_with('\\'))
                && best.as_ref().is_none_or(|(len, _)| device.len() > *len)
            {
                best = Some((device.len(), format!("{drive}{rest}")));
            }
        }
        p = best
            .ok_or_else(|| format!("unsupported NT device path: {path}"))?
            .1;
    }
    validate_absolute(&p)?;
    Ok(p)
}

fn normalize_network_device(path: &str) -> Result<Option<String>, String> {
    let prefixes = [
        "\\Device\\LanmanRedirector",
        "\\Device\\Mup\\;LanmanRedirector",
        "\\Device\\Mup\\DfsClient",
        "\\Device\\Mup\\;hgfs",
        "\\Device\\Mup",
    ];
    for (index, prefix) in prefixes.iter().enumerate() {
        if let Some(rest) = suffix(path, prefix) {
            let mut rest = rest
                .strip_prefix('\\')
                .ok_or("invalid network device path")?;
            if rest.starts_with(';') {
                if index == prefixes.len() - 1 {
                    return Err("unsupported network redirector".into());
                }
                rest = rest
                    .split_once('\\')
                    .ok_or("invalid network redirector path")?
                    .1;
            }
            return Ok(Some(format!("\\\\{rest}")));
        }
    }
    Ok(None)
}

fn validate_absolute(p: &str) -> Result<(), String> {
    let parts: Vec<_> = p.split('\\').collect();
    let drive = parts
        .first()
        .is_some_and(|x| x.len() == 2 && x.as_bytes()[0].is_ascii_alphabetic() && x.ends_with(':'));
    let unc =
        p.starts_with("\\\\") && parts.len() >= 4 && !parts[2].is_empty() && !parts[3].is_empty();
    if !(drive && parts.len() >= 2 || unc)
        || parts
            .iter()
            .skip(if unc { 2 } else { 1 })
            .any(|x| x.is_empty() || *x == "." || *x == ".." || x.contains(':'))
    {
        return Err(format!("unsupported or unsafe absolute Windows path: {p}"));
    }
    Ok(())
}

struct Profiles {
    current: String,
    all: String,
    public: String,
}

fn map_virtual<F>(relative: &str, profiles: F) -> Result<String, String>
where
    F: FnOnce() -> Result<Profiles, String>,
{
    let p = relative
        .strip_prefix('\\')
        .ok_or("invalid sandbox-relative path")?;
    let parts: Vec<_> = p.split('\\').collect();
    if parts.len() < 3
        || parts
            .iter()
            .any(|x| x.is_empty() || *x == "." || *x == ".." || x.contains(':'))
    {
        return Err("invalid sandbox-relative executable path".into());
    }
    let tail = parts[2..].join("\\");
    let result = if eq(parts[0], "drive") {
        let drive = parts[1];
        if drive.len() != 1 || !drive.as_bytes()[0].is_ascii_alphabetic() {
            return Err("unsupported Sandboxie drive volume variant".into());
        }
        format!("{drive}:\\{tail}")
    } else if eq(parts[0], "share") {
        if parts.len() < 4 {
            return Err("invalid Sandboxie network share path".into());
        }
        format!("\\\\{}\\{tail}", parts[1])
    } else if eq(parts[0], "user") {
        let kind = parts[1];
        if !(eq(kind, "current") || eq(kind, "all") || eq(kind, "public")) {
            return Err("unsupported Sandboxie user profile layout".into());
        }
        let p = profiles()?;
        let base = if eq(kind, "current") {
            p.current
        } else if eq(kind, "all") {
            p.all
        } else {
            p.public
        };
        format!("{}\\{tail}", base.trim_end_matches('\\'))
    } else {
        return Err("unsupported Sandboxie path layout".into());
    };
    validate_absolute(&result)?;
    Ok(result)
}

fn token(process: Handle) -> Result<OwnedHandle, String> {
    let mut t = null_mut();
    if unsafe { OpenProcessToken(process, 8, &mut t) } == 0 {
        return Err(win_error("OpenProcessToken"));
    }
    Ok(OwnedHandle(t))
}
fn token_sid(token: &OwnedHandle) -> Result<String, String> {
    let mut needed = 0;
    unsafe {
        GetTokenInformation(token.0, 1, null_mut(), 0, &mut needed);
    }
    if needed == 0 || needed > 65536 {
        return Err(win_error("GetTokenInformation size"));
    }
    // TOKEN_USER begins with a SID pointer; aligned storage is required.
    let mut buf = vec![0usize; (needed as usize + size_of::<usize>() - 1) / size_of::<usize>()];
    if unsafe {
        GetTokenInformation(
            token.0,
            1,
            buf.as_mut_ptr().cast(),
            (buf.len() * size_of::<usize>()) as u32,
            &mut needed,
        )
    } == 0
    {
        return Err(win_error("GetTokenInformation"));
    }
    let mut text = null_mut();
    if unsafe { ConvertSidToStringSidW(buf[0] as *const c_void, &mut text) } == 0 {
        return Err(win_error("ConvertSidToStringSidW"));
    }
    let result = (|| unsafe {
        let len = (0..256)
            .find(|i| *text.add(*i) == 0)
            .ok_or("SID string too long")?;
        String::from_utf16(std::slice::from_raw_parts(text, len))
            .map_err(|_| "invalid SID string".to_owned())
    })();
    unsafe {
        LocalFree(text.cast());
    }
    result
}
fn known_folder(id: &Guid) -> Result<String, String> {
    let mut p = null_mut();
    let hr = unsafe { SHGetKnownFolderPath(id, 0, null_mut(), &mut p) };
    if hr < 0 {
        return Err(format!("SHGetKnownFolderPath failed: 0x{:08X}", hr as u32));
    }
    if p.is_null() {
        return Err("SHGetKnownFolderPath returned null".into());
    }
    let result = (|| unsafe {
        let len = (0..32768)
            .find(|i| *p.add(*i) == 0)
            .ok_or("known folder path too long")?;
        String::from_utf16(std::slice::from_raw_parts(p, len))
            .map_err(|_| "invalid known folder UTF-16".to_owned())
    })();
    unsafe {
        CoTaskMemFree(p.cast());
    }
    result
}
fn profile_paths(process: &OwnedHandle, owner: &str) -> Result<Profiles, String> {
    let current = token(unsafe { GetCurrentProcess() })?;
    let target = token(process.0)?;
    if !eq(&token_sid(&current)?, owner) || !eq(&token_sid(&target)?, owner) {
        return Err(
            "Sandboxie profile owner cannot be verified against both process tokens".into(),
        );
    }
    let mut buf = vec![0u16; 32768];
    let mut len = buf.len() as u32;
    if unsafe { GetUserProfileDirectoryW(current.0, buf.as_mut_ptr(), &mut len) } == 0 {
        return Err(win_error("GetUserProfileDirectoryW"));
    }
    Ok(Profiles {
        current: normalize_path(&from_wide(&buf)?)?,
        all: normalize_path(&known_folder(&PROGRAM_DATA)?)?,
        public: normalize_path(&known_folder(&PUBLIC)?)?,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    fn profiles() -> Result<Profiles, String> {
        Ok(Profiles {
            current: "C:\\Users\\ユーザー".into(),
            all: "C:\\ProgramData".into(),
            public: "C:\\Users\\Public".into(),
        })
    }
    #[test]
    fn service_commands() {
        assert_eq!(
            parse_service_path("\"C:\\Program Files\\Sandboxie\\SbieSvc.exe\"").unwrap(),
            "C:\\Program Files\\Sandboxie\\SbieSvc.exe"
        );
        assert!(parse_service_path("C:\\Program Files\\SbieSvc.exe").is_err());
        assert!(parse_service_path("\"C:\\SbieSvc.exe\" -arg").is_err());
        assert!(parse_service_path("\"C:\\SbieSvc.exe").is_err());
    }
    #[test]
    fn mapping_layouts() {
        assert_eq!(
            map_virtual("\\DrIvE\\c\\Games\\遊び.exe", profiles).unwrap(),
            "c:\\Games\\遊び.exe"
        );
        assert_eq!(
            map_virtual("\\user\\current\\Desktop\\a.exe", profiles).unwrap(),
            "C:\\Users\\ユーザー\\Desktop\\a.exe"
        );
        assert_eq!(
            map_virtual("\\user\\all\\a.exe", profiles).unwrap(),
            "C:\\ProgramData\\a.exe"
        );
        assert_eq!(
            map_virtual("\\user\\public\\a.exe", profiles).unwrap(),
            "C:\\Users\\Public\\a.exe"
        );
        assert_eq!(
            map_virtual("\\share\\server\\share\\a.exe", profiles).unwrap(),
            "\\\\server\\share\\a.exe"
        );
    }
    #[test]
    fn reject_unsafe_or_unknown_layouts() {
        for p in [
            "\\drive\\C~12345678\\a.exe",
            "\\drive\\{123}\\a.exe",
            "\\drive\\C\\..\\a.exe",
            "\\share\\server\\share",
            "\\user\\other\\a.exe",
            "\\snapshot\\x\\a.exe",
            "\\drive\\c\\x:y.exe",
        ] {
            assert!(map_virtual(p, profiles).is_err(), "{p}");
        }
        assert!(map_virtual("\\user\\current\\a.exe", || Err("unknown owner".into())).is_err());
    }
    #[test]
    fn prefix_boundaries_and_normalization() {
        assert_eq!(
            suffix("C:\\BOX\\drive\\c\\a.exe", "c:\\box"),
            Some("\\drive\\c\\a.exe")
        );
        assert_eq!(suffix("C:\\box-other\\a.exe", "c:\\box"), None);
        assert_eq!(
            normalize_path("\\??\\C:\\Box\\a.exe").unwrap(),
            "C:\\Box\\a.exe"
        );
        for path in [
            "\\\\?\\UNC\\server\\share\\a.exe",
            "\\??\\UNC\\server\\share\\a.exe",
        ] {
            assert_eq!(normalize_path(path).unwrap(), "\\\\server\\share\\a.exe");
        }
        assert_eq!(
            normalize_path("\\Device\\Mup\\server\\share\\a.exe").unwrap(),
            "\\\\server\\share\\a.exe"
        );
        assert_eq!(
            normalize_path("\\Device\\Mup\\;LanmanRedirector\\;X:0000000000\\server\\share\\a.exe")
                .unwrap(),
            "\\\\server\\share\\a.exe"
        );
        assert!(normalize_path("\\Device\\Mup\\;RdpDr\\server\\share\\a.exe").is_err());
        assert!(normalize_path("\\??\\Volume{abc}\\a.exe").is_err());
    }

    #[test]
    fn connection_requires_both_sandboxie_files() {
        let dir = std::env::temp_dir().join(format!("primula-sandboxie-{}", uuid::Uuid::new_v4()));
        std::fs::create_dir(&dir).unwrap();
        let path = dir.to_str().unwrap();
        std::fs::write(dir.join("SbieDll.dll"), []).unwrap();
        assert!(
            Sandboxie::connect(Some(path))
                .err()
                .unwrap()
                .contains("Start.exe")
        );
        std::fs::remove_file(dir.join("SbieDll.dll")).unwrap();
        std::fs::write(dir.join("Start.exe"), []).unwrap();
        assert!(
            Sandboxie::connect(Some(path))
                .err()
                .unwrap()
                .contains("SbieDll.dll")
        );
        std::fs::remove_file(dir.join("Start.exe")).unwrap();
        std::fs::remove_dir(dir).unwrap();
    }

    #[test]
    #[ignore = "requires an installed, running Sandboxie service and driver"]
    fn installed_driver_smoke_test() {
        assert!(Sandboxie::connect(Some("relative-path")).is_err());
        let sbie = Sandboxie::connect(None).unwrap();
        assert!(sbie.start_exe().unwrap().is_file());
        let pid = std::process::id();
        let image = std::env::current_exe().unwrap();
        let image = image.to_str().unwrap();
        let cmd = std::env::var("COMSPEC").unwrap();
        let mut children: Vec<_> = (0..3)
            .map(|_| {
                std::process::Command::new(&cmd)
                    .args(["/c", "pause"])
                    .stdin(std::process::Stdio::piped())
                    .stdout(std::process::Stdio::null())
                    .spawn()
                    .unwrap()
            })
            .collect();
        std::thread::scope(|scope| {
            for child in &children {
                let sbie = &sbie;
                let cmd = &cmd;
                let child_pid = child.id();
                scope.spawn(move || {
                    assert!(sbie.inspect_process(child_pid, cmd).unwrap().is_none())
                });
            }
            scope.spawn(|| assert!(sbie.inspect_process(pid, image).unwrap().is_none()));
        });
        for mut child in children.drain(..) {
            let id = child.id();
            child.kill().unwrap();
            child.wait().unwrap();
            assert!(sbie.inspect_process(id, &cmd).is_err());
        }
        assert!(sbie.inspect_process(pid, "C:\\not-the-image.exe").is_err());
        let path = sbie.box_path("DefaultBox").unwrap();
        assert!(
            Path::new(&path).is_absolute() && path.ends_with("\\DefaultBox"),
            "{path}"
        );
        assert!(sbie.box_path("").is_err());
    }

    #[test]
    #[ignore = "requires a running sandboxed process and expected values in the environment"]
    fn inspect_live_boxed_process() {
        let pid: u32 = std::env::var("PRIMULA_SANDBOX_TEST_PID")
            .unwrap()
            .parse()
            .unwrap();
        let path = std::env::var("PRIMULA_SANDBOX_TEST_PATH").unwrap();
        let expected_box = std::env::var("PRIMULA_SANDBOX_TEST_BOX").unwrap();
        let expected_path = std::env::var("PRIMULA_SANDBOX_TEST_VIRTUAL_PATH").unwrap();
        let sandboxie = Sandboxie::connect(None).unwrap();
        let process = sandboxie
            .inspect_process(pid, &path)
            .unwrap()
            .expect("process is not sandboxed");
        assert_eq!(process.box_name, expected_box);
        assert!(
            eq(&process.virtual_executable_path, &expected_path),
            "virtual path: {}",
            process.virtual_executable_path
        );
    }
}
