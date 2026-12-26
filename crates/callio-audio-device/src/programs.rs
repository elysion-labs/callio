//! Which programs run, what they are called and what they look like.

use std::{collections::HashMap, ffi::c_void, ptr};

use ::windows::{
    Win32::{
        Foundation::{CloseHandle, FILETIME, HANDLE, WAIT_OBJECT_0},
        Graphics::Gdi::{
            BI_RGB, BITMAPINFO, BITMAPINFOHEADER, DIB_RGB_COLORS, DeleteObject, GetDC, GetDIBits,
            HBITMAP, ReleaseDC,
        },
        Storage::FileSystem::{GetFileVersionInfoSizeW, GetFileVersionInfoW, VerQueryValueW},
        System::{
            Diagnostics::ToolHelp::{
                CreateToolhelp32Snapshot, PROCESSENTRY32W, Process32FirstW, Process32NextW,
                TH32CS_SNAPPROCESS,
            },
            Threading::{
                GetProcessTimes, OpenProcess, PROCESS_ACCESS_RIGHTS, PROCESS_NAME_WIN32,
                PROCESS_QUERY_LIMITED_INFORMATION, PROCESS_SYNCHRONIZE, QueryFullProcessImageNameW,
                WaitForSingleObject,
            },
        },
        UI::{
            Shell::SHDefExtractIconW,
            WindowsAndMessaging::{DestroyIcon, GetIconInfo, HICON, ICONINFO},
        },
    },
    core::{HSTRING, PWSTR, w},
};

use crate::{AudioError, Picture, Program};

/// Enough for an icon of 24 points on a dense screen.
const ICON_SIDE: u32 = 48;

impl From<::windows::core::Error> for AudioError {
    fn from(error: ::windows::core::Error) -> Self {
        Self(error.message())
    }
}

/// An open handle of a process.
pub(crate) struct Process(HANDLE);

impl Process {
    /// Watches whether a [`Program`] runs, by its identifier. Returns its number too.
    pub(crate) fn open(program: u64) -> Result<(Self, u32), AudioError> {
        let id = program as u32;
        let process = Self::with(id, PROCESS_SYNCHRONIZE | PROCESS_QUERY_LIMITED_INFORMATION)?;
        if process.program(id)? == program {
            Ok((process, id))
        } else {
            Err(AudioError("the program ended".to_owned()))
        }
    }

    /// Identifies the program of this process. Windows uses the numbers of processes
    /// again, so that the time of its start belongs to it.
    fn program(&self, id: u32) -> Result<u64, AudioError> {
        let mut times = [FILETIME::default(); 4];
        let [started, ended, kernel, user] = &mut times;
        // SAFETY: the handle is open and all four can be written.
        unsafe { GetProcessTimes(self.0, started, ended, kernel, user) }?;
        let started = u64::from(started.dwHighDateTime) << 32 | u64::from(started.dwLowDateTime);
        // Milliseconds, of which the lower half goes round in weeks.
        Ok((started / 10_000) << 32 | u64::from(id))
    }

    fn with(id: u32, rights: PROCESS_ACCESS_RIGHTS) -> Result<Self, AudioError> {
        // SAFETY: the handle is closed with this value.
        Ok(Self(unsafe { OpenProcess(rights, false, id) }?))
    }

    pub(crate) fn has_ended(&self) -> bool {
        // SAFETY: the handle is open.
        unsafe { WaitForSingleObject(self.0, 0) == WAIT_OBJECT_0 }
    }

    /// The path of its program.
    fn path(&self) -> Option<String> {
        let mut path = [0; 1_024];
        let mut length = path.len() as u32;
        // SAFETY: `length` is the length of `path`, and then of what was written.
        unsafe {
            QueryFullProcessImageNameW(
                self.0,
                PROCESS_NAME_WIN32,
                PWSTR(path.as_mut_ptr()),
                &raw mut length,
            )
        }
        .ok()?;
        Some(String::from_utf16_lossy(&path[..length as usize]))
    }
}

impl Drop for Process {
    fn drop(&mut self) {
        // SAFETY: the handle is open and belongs to this value.
        let _ = unsafe { CloseHandle(self.0) };
    }
}

/// Every process: its parent and the file name of its program.
type Family = HashMap<u32, (u32, String)>;

/// The programs that have something to do with sound.
pub(crate) struct Programs {
    family: Family,
    /// Whether each plays something, by the first process of the program.
    sounding: HashMap<u32, bool>,
}

impl Programs {
    pub(crate) fn running() -> Result<Self, AudioError> {
        let mut family = Family::new();
        // SAFETY: the snapshot is closed with this value.
        let snapshot = Process(unsafe { CreateToolhelp32Snapshot(TH32CS_SNAPPROCESS, 0) }?);
        let mut entry = PROCESSENTRY32W {
            dwSize: size_of::<PROCESSENTRY32W>() as u32,
            ..Default::default()
        };
        // SAFETY: the snapshot is open and the entry tells its size.
        let mut more = unsafe { Process32FirstW(snapshot.0, &raw mut entry) };
        while more.is_ok() {
            let name = until_nul(&entry.szExeFile).to_lowercase();
            family.insert(entry.th32ProcessID, (entry.th32ParentProcessID, name));
            // SAFETY: as above.
            more = unsafe { Process32NextW(snapshot.0, &raw mut entry) };
        }
        Ok(Self {
            family,
            sounding: HashMap::new(),
        })
    }

    /// The program of a process that has a sound session, by its first process. `None`
    /// for this app and for Windows itself.
    pub(crate) fn program_of(&self, process: u32) -> Option<u32> {
        let first = first_of(&self.family, process);
        let us = first_of(&self.family, std::process::id());
        (process != 0 && first != us).then_some(first)
    }

    pub(crate) fn add(&mut self, program: u32, sounds: bool) {
        *self.sounding.entry(program).or_default() |= sounds;
    }

    /// Those that can be read, the ones that play something first.
    pub(crate) fn list(self) -> Vec<Program> {
        let programs = self.sounding.into_iter().filter_map(|(id, sounds)| {
            let process = Process::with(id, PROCESS_QUERY_LIMITED_INFORMATION).ok()?;
            let path = process.path()?;
            Some(Program {
                id: process.program(id).ok()?,
                name: description(&path).unwrap_or_else(|| file_name(&path)),
                icon: icon(&path),
                sounds,
            })
        });
        let mut programs: Vec<_> = programs.collect();
        programs.sort_by_cached_key(|p| (!p.sounds, p.name.to_lowercase(), p.id));
        programs
    }
}

/// The first process of the same program among the ancestors. Browsers play sound in a
/// process of their own.
fn first_of(family: &Family, process: u32) -> u32 {
    let mut first = process;
    // Identifiers are used again, so that the ancestors may go round in a circle.
    for _ in 0..family.len() {
        let Some((parent, name)) = family.get(&first) else {
            break;
        };
        match family.get(parent) {
            Some((_, above)) if above == name && *parent != first => first = *parent,
            _ => break,
        }
    }
    first
}

fn until_nul(text: &[u16]) -> String {
    let length = text.iter().position(|c| *c == 0).unwrap_or(text.len());
    String::from_utf16_lossy(&text[..length])
}

fn file_name(path: &str) -> String {
    let name = path.rsplit('\\').next().unwrap_or(path);
    let stem = name.rsplit_once('.').map_or(name, |(stem, _)| stem);
    stem.to_owned()
}

/// What the program calls itself.
fn description(path: &str) -> Option<String> {
    let path = HSTRING::from(path);
    // SAFETY: the path ends with a zero.
    let size = unsafe { GetFileVersionInfoSizeW(&path, None) };
    if size == 0 {
        return None;
    }
    let mut info = vec![0_u8; size as usize];
    // SAFETY: `info` has the size that is given.
    unsafe { GetFileVersionInfoW(&path, None, size, info.as_mut_ptr().cast()) }.ok()?;
    let mut value: *mut c_void = ptr::null_mut();
    let mut length = 0;
    // SAFETY: `info` was filled above. The value points into it.
    let found = unsafe {
        VerQueryValueW(
            info.as_ptr().cast(),
            w!("\\VarFileInfo\\Translation"),
            &raw mut value,
            &raw mut length,
        )
    };
    if !found.as_bool() || length < 4 {
        return None;
    }
    // SAFETY: the value has at least two numbers of 16 bits.
    let [language, page] = unsafe { value.cast::<[u16; 2]>().read_unaligned() };
    let name = format!("\\StringFileInfo\\{language:04x}{page:04x}\\FileDescription");
    // SAFETY: as above.
    let found = unsafe {
        VerQueryValueW(
            info.as_ptr().cast(),
            &HSTRING::from(name),
            &raw mut value,
            &raw mut length,
        )
    };
    if !found.as_bool() || value.is_null() {
        return None;
    }
    let units = (0..length as usize).map(|index| {
        // SAFETY: the text has `length` units inside `info`.
        unsafe { value.cast::<u16>().add(index).read_unaligned() }
    });
    let text = until_nul(&units.collect::<Vec<_>>());
    let text = text.trim();
    (!text.is_empty()).then(|| text.to_owned())
}

fn icon(path: &str) -> Option<Picture> {
    let mut icon = HICON::default();
    // SAFETY: the path ends with a zero and `icon` can be written.
    let found = unsafe {
        SHDefExtractIconW(
            &HSTRING::from(path),
            0,
            0,
            Some(&raw mut icon),
            None,
            ICON_SIDE,
        )
    };
    if found.is_err() || icon.is_invalid() {
        return None;
    }
    let mut parts = ICONINFO::default();
    // SAFETY: the icon is valid. Its bitmaps are deleted below.
    let read = unsafe { GetIconInfo(icon, &raw mut parts) };
    let picture = read.is_ok().then(|| pixels(parts.hbmColor)).flatten();
    // SAFETY: all of these were made for this function and are not used any more.
    unsafe {
        let _ = DeleteObject(parts.hbmColor.into());
        let _ = DeleteObject(parts.hbmMask.into());
        let _ = DestroyIcon(icon);
    }
    picture
}

fn pixels(bitmap: HBITMAP) -> Option<Picture> {
    let side = ICON_SIDE as i32;
    let mut info = BITMAPINFO {
        bmiHeader: BITMAPINFOHEADER {
            biSize: size_of::<BITMAPINFOHEADER>() as u32,
            biWidth: side,
            // From the top.
            biHeight: -side,
            biPlanes: 1,
            biBitCount: 32,
            biCompression: BI_RGB.0,
            ..Default::default()
        },
        ..Default::default()
    };
    let mut rgba = vec![0_u8; (ICON_SIDE * ICON_SIDE * 4) as usize];
    // SAFETY: the buffer holds as many rows as are asked for, in the format of `info`.
    let rows = unsafe {
        let screen = GetDC(None);
        let rows = GetDIBits(
            screen,
            bitmap,
            0,
            ICON_SIDE,
            Some(rgba.as_mut_ptr().cast()),
            &raw mut info,
            DIB_RGB_COLORS,
        );
        ReleaseDC(None, screen);
        rows
    };
    // Icons of old programs have no alpha, and would not show.
    if rows != side || rgba.as_chunks::<4>().0.iter().all(|pixel| pixel[3] == 0) {
        return None;
    }
    for pixel in rgba.as_chunks_mut::<4>().0 {
        pixel.swap(0, 2);
    }
    Some(Picture {
        side: ICON_SIDE,
        rgba,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_program_is_one_with_all_its_processes() {
        let family: Family = [
            (1, 0, "explorer.exe"),
            (2, 1, "browser.exe"),
            (3, 2, "browser.exe"),
            (4, 3, "browser.exe"),
            (5, 9, "player.exe"),
            // The parent ended, and its number went to a child.
            (6, 7, "game.exe"),
            (7, 6, "game.exe"),
        ]
        .into_iter()
        .map(|(id, parent, name)| (id, (parent, name.to_owned())))
        .collect();
        for (process, first) in [(4, 2), (2, 2), (5, 5), (8, 8)] {
            assert_eq!(first_of(&family, process), first);
        }
        assert!([6, 7].contains(&first_of(&family, 6)));
    }

    #[test]
    fn a_number_that_is_used_again_is_another_program() {
        let us = std::process::id();
        let program = Process::with(us, PROCESS_QUERY_LIMITED_INFORMATION)
            .and_then(|process| process.program(us))
            .unwrap();
        let (process, id) = Process::open(program).unwrap();
        assert_eq!(id, us);
        assert!(!process.has_ended());
        let later = program + (1 << 32);
        assert!(Process::open(later).is_err());
    }

    #[test]
    fn programs_have_names_and_icons() {
        let path = r"C:\Windows\explorer.exe";
        assert!(description(path).is_some());
        let picture = icon(path).unwrap();
        assert_eq!(picture.rgba.len(), 48 * 48 * 4);
        assert_eq!(file_name(path), "explorer");
        assert_eq!(description(r"C:\nothing.exe"), None);
    }
}
