//! The entry in Windows' list of apps that the installer (`tools/installer/unbound.wxs`) makes.

use std::path::{Path, PathBuf};

use windows::Win32::System::Registry::{
    HKEY_CURRENT_USER, REG_SZ, RRF_RT_REG_SZ, RegGetValueW, RegSetKeyValueW,
};
use windows::core::{HSTRING, PCWSTR, w};

use crate::update::{Version, own_folder};

const ENTRY: PCWSTR = w!(r"Software\Microsoft\Windows\CurrentVersion\Uninstall\Unbound");

/// An update replaces the files but not the version that Windows lists.
pub fn correct_listed_version() {
    if let Some(folder) = own_folder() {
        list_version(ENTRY, &folder, &Version::current().to_string());
    }
}

/// Does nothing if the entry is missing or another folder's.
fn list_version(entry: PCWSTR, folder: &Path, version: &str) {
    let real = |p: &Path| p.canonicalize().ok();
    let listed = read(entry, w!("InstallLocation")).and_then(|l| real(&PathBuf::from(l)));
    let is_listed = listed.is_some() && listed == real(folder);
    let name = w!("DisplayVersion");
    if is_listed && read(entry, name).is_some_and(|v| v != version) {
        write(entry, name, version);
    }
}

fn read(entry: PCWSTR, name: PCWSTR) -> Option<String> {
    const LONGEST: usize = 1024;
    let mut text = [0u16; LONGEST];
    let mut bytes = size_of_val(&text) as u32;
    // SAFETY: `bytes` is the size of `text`, which outlives the call.
    unsafe {
        RegGetValueW(
            HKEY_CURRENT_USER,
            entry,
            name,
            RRF_RT_REG_SZ,
            None,
            Some(text.as_mut_ptr().cast()),
            Some(&mut bytes),
        )
    }
    .ok()
    .ok()?;
    let end = text.iter().position(|c| *c == 0)?;
    String::from_utf16(&text[..end]).ok()
}

/// A wrong version in the list does no harm, so failing to write it is not reported.
fn write(entry: PCWSTR, name: PCWSTR, value: &str) {
    let value = HSTRING::from(value);
    let bytes = (value.len() + 1) * size_of::<u16>();
    // SAFETY: an HSTRING ends in a zero that its length leaves out, so `bytes` are readable.
    let _ = unsafe {
        RegSetKeyValueW(
            HKEY_CURRENT_USER,
            entry,
            name,
            REG_SZ.0,
            Some(value.as_ptr().cast()),
            bytes as u32,
        )
    };
}

#[cfg(test)]
mod tests {
    use windows::Win32::System::Registry::RegDeleteKeyW;

    use super::*;

    #[test]
    fn only_the_listed_folder_changes_the_version() {
        let entry = w!(r"Software\UnboundTestOfListedVersion");
        let version = || read(entry, w!("DisplayVersion"));
        let [ours, other] = [std::env::temp_dir(), std::env::current_dir().unwrap()];

        list_version(entry, &ours, "2.0.0");
        assert_eq!(version(), None, "nothing is installed");

        write(entry, w!("DisplayVersion"), "1.0.0");
        write(entry, w!("InstallLocation"), &ours.to_string_lossy());
        list_version(entry, &other, "2.0.0");
        assert_eq!(version().as_deref(), Some("1.0.0"));
        list_version(entry, &ours, "2.0.0");
        assert_eq!(version().as_deref(), Some("2.0.0"));

        // SAFETY: a key that only this test uses.
        unsafe { RegDeleteKeyW(HKEY_CURRENT_USER, entry) }
            .ok()
            .unwrap();
    }
}
