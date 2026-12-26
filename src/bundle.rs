//! 匯出獨立 exe：把腳本接在執行檔尾端，啟動時讀回來。
//! 格式：原始 exe + JSON + JSON 長度 (u64 LE) + 識別碼
use crate::model::{self, Script};
use std::{fs, io::{self, Read, Seek, SeekFrom}, path::{Path, PathBuf}};

const MAGIC: &[u8; 8] = b"YORUMCR2";

pub fn read(exe: &Path) -> io::Result<Option<Script>> {
    let mut f = fs::File::open(exe)?;
    let size = f.metadata()?.len();
    if size < 16 { return Ok(None); }
    let mut tail = [0u8; 16];
    f.seek(SeekFrom::Start(size - 16))?;
    f.read_exact(&mut tail)?;
    if &tail[8..] != MAGIC { return Ok(None); }
    let len = u64::from_le_bytes(tail[..8].try_into().unwrap_or_default());
    if len > model::MAX_FILE || len > size - 16 { return Err(io::Error::other("內含的腳本已損壞")); }
    f.seek(SeekFrom::Start(size - 16 - len))?;
    let mut b = vec![0; len as usize];
    f.read_exact(&mut b)?;
    model::parse(&b).map(Some)
}

pub fn write(base: &Path, s: &Script, out: &Path) -> io::Result<()> {
    let mut b = fs::read(base)?;
    let j = model::to_bytes(s)?;
    b.extend_from_slice(&j);
    b.extend_from_slice(&(j.len() as u64).to_le_bytes());
    b.extend_from_slice(MAGIC);
    let tmp = out.with_extension("tmp");
    fs::write(&tmp, b)?;
    fs::rename(&tmp, out).inspect_err(|_| { let _ = fs::remove_file(&tmp); })
}

/// 系統的另存新檔視窗；會阻塞，要在自己的執行緒呼叫。
pub fn ask_path(name: &str) -> Option<PathBuf> {
    use windows_sys::Win32::UI::Controls::Dialogs::*;
    let safe: String = name.chars().map(|c| if c.is_control() || "\\/:*?\"<>|.".contains(c) { '_' } else { c }).collect();
    let mut buf = [0u16; 2048];
    for (d, c) in buf.iter_mut().zip(safe.encode_utf16().take(200)) { *d = c; }
    let w = |s: &str| s.encode_utf16().collect::<Vec<u16>>();
    let (filter, ext, title) = (w("執行檔 (*.exe)\0*.exe\0\0"), w("exe\0"), w("匯出獨立執行檔\0"));
    unsafe {
        let mut o: OPENFILENAMEW = std::mem::zeroed();
        o.lStructSize = size_of::<OPENFILENAMEW>() as u32;
        o.lpstrFilter = filter.as_ptr();
        o.lpstrFile = buf.as_mut_ptr();
        o.nMaxFile = buf.len() as u32;
        o.lpstrDefExt = ext.as_ptr();
        o.lpstrTitle = title.as_ptr();
        o.Flags = OFN_OVERWRITEPROMPT | OFN_NOCHANGEDIR | OFN_PATHMUSTEXIST | OFN_HIDEREADONLY;
        if GetSaveFileNameW(&mut o) == 0 { return None; }
    }
    let n = buf.iter().position(|c| *c == 0)?;
    let mut p = PathBuf::from(String::from_utf16_lossy(&buf[..n]));
    if !p.extension().is_some_and(|e| e.eq_ignore_ascii_case("exe")) { p.as_mut_os_string().push(".exe"); }
    Some(p)
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn roundtrip_and_corruption() {
        let d = std::env::temp_dir().join(format!("yoru-bundle-{}", std::process::id()));
        fs::create_dir_all(&d).unwrap();
        let (base, out) = (d.join("base.exe"), d.join("out.exe"));
        fs::write(&base, vec![7u8; 100]).unwrap();
        assert!(read(&base).unwrap().is_none());
        let s = Script { name: "測試".into(), ..Default::default() };
        write(&base, &s, &out).unwrap();
        assert_eq!(read(&out).unwrap().unwrap(), s);
        let mut bad = vec![0u8; 20];
        bad.extend(u64::MAX.to_le_bytes());
        bad.extend(MAGIC);
        fs::write(&base, bad).unwrap();
        assert!(read(&base).is_err());
        fs::remove_dir_all(&d).unwrap();
    }
}
