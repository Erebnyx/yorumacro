//! 腳本格式、驗證與存檔。
use serde::{Deserialize, Serialize};
use std::{fs, io, io::Read, path::{Path, PathBuf}};

pub const MAX_STEPS: usize = 5000;
pub const MAX_PATH_POINTS: usize = 200;
pub const MAX_FILE: u64 = 8 * 1024 * 1024;
const MAX_MS: u32 = 3_600_000;
/// 每次動作後的最短間隔，避免無限循環把系統塞爆。
pub const MIN_DELAY_MS: u32 = 5;

#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
pub struct Span { pub min: u32, pub max: u32 }
impl Span {
    fn fix(&mut self, floor: u32) {
        self.min = self.min.clamp(floor, MAX_MS);
        self.max = self.max.clamp(self.min, MAX_MS);
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Mods { pub ctrl: bool, pub shift: bool, pub alt: bool }

#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
pub struct Hotkey { pub vk: u8, #[serde(default)] pub mods: Mods }

#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
pub enum Kind { Click, Drag, Wheel, Key, Wait, Color }
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
pub enum Button { Left, Right, Middle }
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
pub enum Mode { Foreground, Background }

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Step {
    pub enabled: bool,
    pub kind: Kind,
    /// 相對目標視窗內容區的比例 (0..1)，視窗移動或縮放都有效。
    pub x: f32,
    pub y: f32,
    /// 拖曳終點
    pub x2: f32,
    pub y2: f32,
    /// 錄到的拖曳路徑 [x, y, 時間比例 0..1]，空的就是直線
    pub path: Vec<[f32; 3]>,
    /// 滾輪格數，正 = 上 / 右
    pub wheel: i32,
    pub horizontal: bool,
    /// 等待顏色
    pub color: [u8; 3],
    pub tolerance: u8,
    /// 毫秒，0 = 一直等
    pub timeout: u32,
    pub stop_on_timeout: bool,
    pub button: Button,
    pub vk: u8,
    pub mods: Mods,
    pub repeat: u32,
    pub hold: Span,
    pub delay: Span,
    pub jitter: u32,
}
impl Default for Step {
    fn default() -> Self {
        Step { enabled: true, kind: Kind::Click, x: 0.5, y: 0.5, x2: 0.6, y2: 0.5, path: vec![], wheel: -1, horizontal: false,
            color: [255, 255, 255], tolerance: 10, timeout: 10_000, stop_on_timeout: true, button: Button::Left, vk: b'A',
            mods: Mods::default(), repeat: 1, hold: Span { min: 20, max: 50 },
            delay: Span { min: 10, max: 100 }, jitter: 2 }
    }
}

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Target { pub exe: String, pub title: String }

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Script {
    pub name: String,
    pub target: Target,
    /// Foreground = 切走暫停；Background = 切走繼續
    pub mode: Mode,
    pub trigger: Hotkey,
    pub record: Hotkey,
    pub stop: Hotkey,
    /// 0 = 無限循環
    pub loops: u32,
    pub steps: Vec<Step>,
}
impl Default for Script {
    fn default() -> Self {
        let k = |vk| Hotkey { vk, mods: Mods::default() };
        Script { name: "新腳本".into(), target: Target::default(), mode: Mode::Background,
            trigger: k(b'N'), record: k(b'P'), stop: k(0x7B), loops: 1, steps: vec![] }
    }
}
impl Script {
    /// 檔案可能被手改或來自別人，載入後一律夾到安全範圍。
    pub fn sanitize(&mut self) {
        let clean = |s: &mut String, n: usize| *s = s.chars().filter(|c| !c.is_control()).take(n).collect();
        clean(&mut self.name, 60);
        clean(&mut self.target.exe, 260);
        clean(&mut self.target.title, 200);
        self.loops = self.loops.min(1_000_000);
        self.steps.truncate(MAX_STEPS);
        for s in &mut self.steps {
            let unit = |v: &mut f32| *v = if v.is_finite() { v.clamp(0.0, 1.0) } else { 0.5 };
            for v in [&mut s.x, &mut s.y, &mut s.x2, &mut s.y2] { unit(v); }
            s.path.truncate(MAX_PATH_POINTS);
            s.path.iter_mut().flatten().for_each(unit);
            s.path.sort_by(|a, b| a[2].total_cmp(&b[2]));
            s.wheel = s.wheel.clamp(-100, 100);
            s.timeout = s.timeout.min(MAX_MS);
            s.repeat = s.repeat.clamp(1, 100_000);
            s.jitter = s.jitter.min(500);
            s.hold.fix(0);
            s.delay.fix(MIN_DELAY_MS);
        }
    }
    /// 不能啟動的原因。
    pub fn problem(&self) -> Option<&'static str> {
        let (a, b, c) = (self.trigger.vk, self.record.vk, self.stop.vk);
        if a == b || b == c || a == c { return Some("啟動、記點、緊急停止不能用同一個鍵"); }
        if self.target.exe.is_empty() { return Some("還沒選目標視窗"); }
        if !self.steps.iter().any(|s| s.enabled) { return Some("腳本裡沒有啟用的步驟"); }
        None
    }
}

/// 檔名由程式產生，與使用者輸入的名稱無關，因此名稱不會影響路徑。
pub fn new_path(dir: &Path) -> PathBuf {
    let t = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_or(0, |d| d.as_nanos());
    dir.join(format!("script-{t}.json"))
}

pub fn load(path: &Path) -> io::Result<Script> {
    let mut buf = Vec::new();
    fs::File::open(path)?.take(MAX_FILE + 1).read_to_end(&mut buf)?;
    if buf.len() as u64 > MAX_FILE { return Err(io::Error::other("檔案太大")); }
    parse(&buf)
}
pub fn parse(buf: &[u8]) -> io::Result<Script> {
    let mut s: Script = serde_json::from_slice(buf).map_err(io::Error::other)?;
    s.sanitize();
    Ok(s)
}
pub fn to_bytes(s: &Script) -> io::Result<Vec<u8>> {
    let b = serde_json::to_vec(s).map_err(io::Error::other)?;
    if b.len() as u64 > MAX_FILE { return Err(io::Error::other("腳本太大，請減少錄製的拖曳")); }
    Ok(b)
}

/// 先寫暫存檔再改名，中途當機不會弄壞原檔。
pub fn save(path: &Path, s: &Script) -> io::Result<()> {
    let tmp = path.with_extension("tmp");
    fs::write(&tmp, to_bytes(s)?)?;
    fs::rename(&tmp, path)
}

/// 刪除只是移到 deleted 資料夾，可以救回。
pub fn discard(path: &Path) -> io::Result<()> {
    let (Some(dir), Some(name)) = (path.parent(), path.file_name()) else { return Ok(()) };
    let bin = dir.join("deleted");
    fs::create_dir_all(&bin)?;
    fs::rename(path, bin.join(name))
}

pub fn load_all(dir: &Path) -> (Vec<(PathBuf, Script)>, Vec<String>) {
    let (mut ok, mut bad) = (vec![], vec![]);
    let mut paths: Vec<_> = fs::read_dir(dir).into_iter().flatten().flatten().map(|e| e.path())
        .filter(|p| p.is_file() && p.extension().is_some_and(|e| e == "json")).collect();
    paths.sort();
    for p in paths {
        match load(&p) {
            Ok(s) => ok.push((p, s)),
            Err(e) => bad.push(format!("讀不到 {}：{e}", p.file_name().unwrap_or_default().to_string_lossy())),
        }
    }
    (ok, bad)
}

pub fn key_name(vk: u8) -> String {
    match vk {
        b'0'..=b'9' | b'A'..=b'Z' => (vk as char).to_string(),
        0x70..=0x87 => format!("F{}", vk - 0x6F),
        0x60..=0x69 => format!("Num {}", vk - 0x60),
        _ => match vk {
            0x08 => "Backspace", 0x09 => "Tab", 0x0D => "Enter", 0x13 => "Pause", 0x14 => "CapsLock",
            0x1B => "Esc", 0x20 => "Space", 0x21 => "PageUp", 0x22 => "PageDown", 0x23 => "End",
            0x24 => "Home", 0x25 => "Left", 0x26 => "Up", 0x27 => "Right", 0x28 => "Down",
            0x2C => "PrtSc", 0x2D => "Insert", 0x2E => "Delete", 0x5B => "Win", 0x6A => "Num *",
            0x6B => "Num +", 0x6D => "Num -", 0x6E => "Num .", 0x6F => "Num /",
            0x10 | 0xA0 | 0xA1 => "Shift", 0x11 | 0xA2 | 0xA3 => "Ctrl", 0x12 | 0xA4 | 0xA5 => "Alt",
            0xBA => ";", 0xBB => "=", 0xBC => ",", 0xBD => "-", 0xBE => ".", 0xBF => "/",
            0xC0 => "`", 0xDB => "[", 0xDC => "\\", 0xDD => "]", 0xDE => "'",
            _ => return format!("鍵 0x{vk:02X}"),
        }.into(),
    }
}
pub fn combo_name(m: Mods, key: &str) -> String {
    let mut s = String::new();
    if m.ctrl { s += "Ctrl + " }
    if m.shift { s += "Shift + " }
    if m.alt { s += "Alt + " }
    s + key
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn hostile_file_is_clamped() {
        let j = r#"{"name":"../../x\u0000","loops":4294967295,"steps":[{"wheel":-2147483648,"path":[[9,-9,1],[0,0,0]],"x":1e30,"y":-5,"repeat":0,"jitter":99999,"delay":{"min":0,"max":0},"hold":{"min":9,"max":1}}]}"#;
        let mut s: Script = serde_json::from_str(j).unwrap();
        s.sanitize();
        let p = &s.steps[0];
        assert!((0.0..=1.0).contains(&p.x) && p.y == 0.0);
        assert_eq!((p.repeat, p.jitter, p.delay.min, p.hold.max), (1, 500, MIN_DELAY_MS, 9));
        assert_eq!((p.wheel, p.path.clone()), (-100, vec![[0.0, 0.0, 0.0], [1.0, 0.0, 1.0]]));
        assert_eq!(s.loops, 1_000_000);
        assert!(!s.name.contains('\0'));
    }
    #[test]
    fn save_load_discard() {
        let d = std::env::temp_dir().join(format!("yoru-test-{}", std::process::id()));
        fs::create_dir_all(&d).unwrap();
        let p = new_path(&d);
        let s = Script { name: "../../evil".into(), steps: vec![Step::default()], ..Default::default() };
        save(&p, &s).unwrap();
        save(&p, &s).unwrap();
        assert_eq!(load(&p).unwrap(), s);
        fs::write(d.join("bad.json"), "{oops").unwrap();
        let (ok, bad) = load_all(&d);
        assert_eq!((ok.len(), bad.len()), (1, 1));
        discard(&p).unwrap();
        assert!(!p.exists() && d.join("deleted").join(p.file_name().unwrap()).exists());
        fs::remove_dir_all(&d).unwrap();
    }
    #[test]
    fn hotkey_conflict_blocks_start() {
        let mut s = Script { steps: vec![Step::default()], ..Default::default() };
        s.target.exe = "a.exe".into();
        assert!(s.problem().is_none());
        s.stop.vk = s.trigger.vk;
        assert!(s.problem().is_some());
    }
}
