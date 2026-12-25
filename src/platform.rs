//! Platform bridge: console logging, localStorage, URL query params,
//! prefers-color-scheme, prefers-reduced-motion, accessibility DOM sync, and debug hooks.

#[allow(dead_code)]
#[derive(Clone, Copy, Debug)]
pub enum DebugCmd {
    Shoot { angle_deg: f32, power01: f32 },
    MoveMolo { norm_x: f32 },
    SkipTeikkaus,
    SetSeed { seed: u64 },
    OpenRules,
    OpenSetup,
    ResetTips,
}

pub const INPUT_AIM_LEFT: u32 = 1 << 0;
pub const INPUT_AIM_RIGHT: u32 = 1 << 1;
pub const INPUT_POWER_UP: u32 = 1 << 2;
pub const INPUT_POWER_DOWN: u32 = 1 << 3;
pub const INPUT_FINE_AIM: u32 = 1 << 4;

#[cfg(target_arch = "wasm32")]
mod imp {
    use super::DebugCmd;
    use std::sync::atomic::{AtomicBool, AtomicI32, AtomicU32, Ordering};
    use std::sync::Mutex;

    static PENDING_ACTIONS: Mutex<Vec<(i32, i32)>> = Mutex::new(Vec::new());
    static PENDING_DEBUG: Mutex<Vec<DebugCmd>> = Mutex::new(Vec::new());
    static PENDING_AUDIO: Mutex<Option<(bool, f32)>> = Mutex::new(None);
    static PENDING_THEME: Mutex<Option<i32>> = Mutex::new(None);
    static FOCUS: Mutex<(i32, i32)> = Mutex::new((0, 0));
    static INPUT_BITS: AtomicU32 = AtomicU32::new(0);
    static SHOOT_PENDING: AtomicBool = AtomicBool::new(false);
    static THEME_OVERRIDE: AtomicI32 = AtomicI32::new(0);

    #[no_mangle]
    pub extern "C" fn korona_set_input_bits(bits: u32) {
        INPUT_BITS.store(bits, Ordering::Relaxed);
    }

    #[no_mangle]
    pub extern "C" fn korona_trigger_shoot() {
        SHOOT_PENDING.store(true, Ordering::Relaxed);
    }

    #[no_mangle]
    pub extern "C" fn korona_set_audio(muted: i32, volume: f32) {
        if let Ok(mut a) = PENDING_AUDIO.lock() {
            *a = Some((muted != 0, volume.clamp(0.0, 1.0)));
        }
    }

    #[no_mangle]
    pub extern "C" fn korona_set_theme(mode: i32) {
        let clamped = mode.clamp(0, 2);
        THEME_OVERRIDE.store(clamped, Ordering::Relaxed);
        if let Ok(mut t) = PENDING_THEME.lock() {
            *t = Some(clamped);
        }
    }

    #[no_mangle]
    pub extern "C" fn korona_action(code: i32, arg: i32) {
        if let Ok(mut q) = PENDING_ACTIONS.lock() {
            q.push((code, arg));
        }
    }

    #[no_mangle]
    pub extern "C" fn korona_focus(code: i32, arg: i32) {
        if let Ok(mut f) = FOCUS.lock() {
            *f = (code, arg);
        }
    }

    #[no_mangle]
    pub extern "C" fn korona_debug_cmd(cmd: i32, a: f32, b: f32) {
        let parsed = match cmd {
            1 => Some(DebugCmd::Shoot {
                angle_deg: a,
                power01: b,
            }),
            2 => Some(DebugCmd::MoveMolo { norm_x: a }),
            3 => Some(DebugCmd::SkipTeikkaus),
            4 => Some(DebugCmd::SetSeed {
                seed: a.max(0.0) as u64,
            }),
            5 => Some(DebugCmd::OpenRules),
            6 => Some(DebugCmd::OpenSetup),
            7 => Some(DebugCmd::ResetTips),
            _ => None,
        };
        if let (Some(c), Ok(mut q)) = (parsed, PENDING_DEBUG.lock()) {
            q.push(c);
        }
    }

    #[no_mangle]
    pub extern "C" fn korona_debug_seed(seed: u32) {
        if let Ok(mut q) = PENDING_DEBUG.lock() {
            q.push(DebugCmd::SetSeed { seed: seed as u64 });
        }
    }

    #[no_mangle]
    pub extern "C" fn korona_crate_version() -> u32 {
        1
    }

    pub fn focused() -> Option<(i32, i32)> {
        FOCUS.lock().ok().map(|f| *f).filter(|f| f.0 != 0)
    }

    pub fn take_actions() -> Vec<(i32, i32)> {
        PENDING_ACTIONS
            .lock()
            .map(|mut q| std::mem::take(&mut *q))
            .unwrap_or_default()
    }

    pub fn take_debug_cmds() -> Vec<DebugCmd> {
        PENDING_DEBUG
            .lock()
            .map(|mut q| std::mem::take(&mut *q))
            .unwrap_or_default()
    }

    pub fn take_audio_update() -> Option<(bool, f32)> {
        PENDING_AUDIO.lock().ok().and_then(|mut a| a.take())
    }

    pub fn take_theme_update() -> Option<i32> {
        PENDING_THEME.lock().ok().and_then(|mut t| t.take())
    }

    pub fn is_web() -> bool {
        true
    }

    pub fn input_bits() -> u32 {
        INPUT_BITS.load(Ordering::Relaxed)
    }

    pub fn take_shoot_trigger() -> bool {
        SHOOT_PENDING.swap(false, Ordering::Relaxed)
    }

    #[link(wasm_import_module = "env")]
    extern "C" {
        fn korona_log(ptr: *const u8, len: u32);
        fn korona_store_set(kptr: *const u8, klen: u32, vptr: *const u8, vlen: u32);
        #[allow(dead_code)]
        fn korona_store_remove(kptr: *const u8, klen: u32);
        fn korona_store_get(kptr: *const u8, klen: u32, buf: *mut u8, buf_len: u32) -> i32;
        fn korona_query_int(kptr: *const u8, klen: u32) -> i32;
        #[allow(dead_code)]
        fn korona_query_str(kptr: *const u8, klen: u32, buf: *mut u8, buf_len: u32) -> i32;
        fn korona_ready();
        fn korona_sync(ptr: *const u8, len: u32);
        fn korona_state(ptr: *const u8, len: u32);
        fn korona_dark_mode() -> i32;
        fn korona_reduced_motion() -> i32;
        fn korona_open_settings(tab: i32);
        fn korona_notify_muted(muted: i32);
    }

    #[allow(dead_code)]
    pub fn log(s: &str) {
        unsafe { korona_log(s.as_ptr(), s.len() as u32) }
    }

    pub fn store_set(key: &str, val: &str) {
        unsafe {
            korona_store_set(
                key.as_ptr(),
                key.len() as u32,
                val.as_ptr(),
                val.len() as u32,
            )
        }
    }

    #[allow(dead_code)]
    pub fn store_remove(key: &str) {
        unsafe { korona_store_remove(key.as_ptr(), key.len() as u32) }
    }

    pub fn store_get(key: &str) -> Option<String> {
        let mut buf = vec![0u8; 2048];
        let n = unsafe {
            korona_store_get(
                key.as_ptr(),
                key.len() as u32,
                buf.as_mut_ptr(),
                buf.len() as u32,
            )
        };
        if n < 0 {
            return None;
        }
        buf.truncate(n as usize);
        String::from_utf8(buf).ok()
    }

    pub fn query_int(key: &str) -> Option<i32> {
        let v = unsafe { korona_query_int(key.as_ptr(), key.len() as u32) };
        (v >= 0).then_some(v)
    }

    #[allow(dead_code)]
    pub fn query_str(key: &str) -> Option<String> {
        let mut buf = vec![0u8; 256];
        let n = unsafe {
            korona_query_str(
                key.as_ptr(),
                key.len() as u32,
                buf.as_mut_ptr(),
                buf.len() as u32,
            )
        };
        if n < 0 {
            return None;
        }
        buf.truncate(n as usize);
        String::from_utf8(buf).ok()
    }

    pub fn ready() {
        unsafe { korona_ready() }
    }

    pub fn sync(json: &str) {
        unsafe { korona_sync(json.as_ptr(), json.len() as u32) }
    }

    pub fn publish_state(json: &str) {
        unsafe { korona_state(json.as_ptr(), json.len() as u32) }
    }

    pub fn dark_mode() -> bool {
        match THEME_OVERRIDE.load(Ordering::Relaxed) {
            1 => false,
            2 => true,
            _ => unsafe { korona_dark_mode() != 0 },
        }
    }

    pub fn open_settings_tab(tab: i32) -> bool {
        unsafe { korona_open_settings(tab) };
        true
    }

    pub fn notify_muted(muted: bool) {
        unsafe { korona_notify_muted(if muted { 1 } else { 0 }) };
    }

    pub fn reduced_motion() -> bool {
        unsafe { korona_reduced_motion() != 0 }
    }
}

#[cfg(not(target_arch = "wasm32"))]
mod imp {
    use super::DebugCmd;
    use std::path::PathBuf;

    fn store_path(key: &str) -> PathBuf {
        let base = std::env::var_os("XDG_DATA_HOME")
            .map(PathBuf::from)
            .or_else(|| std::env::var_os("HOME").map(|h| PathBuf::from(h).join(".local/share")))
            .unwrap_or_else(std::env::temp_dir);
        base.join("korona").join(format!("{key}.txt"))
    }

    #[allow(dead_code)]
    pub fn log(s: &str) {
        println!("{s}");
    }

    pub fn store_set(key: &str, val: &str) {
        let p = store_path(key);
        if let Some(dir) = p.parent() {
            let _ = std::fs::create_dir_all(dir);
        }
        let _ = std::fs::write(p, val);
    }

    #[allow(dead_code)]
    pub fn store_remove(key: &str) {
        let _ = std::fs::remove_file(store_path(key));
    }

    pub fn store_get(key: &str) -> Option<String> {
        std::fs::read_to_string(store_path(key)).ok()
    }

    pub fn query_int(key: &str) -> Option<i32> {
        std::env::var(format!("KORONA_{}", key.to_uppercase()))
            .ok()
            .and_then(|v| v.parse().ok())
            .filter(|v: &i32| *v >= 0)
    }

    #[allow(dead_code)]
    pub fn query_str(key: &str) -> Option<String> {
        std::env::var(format!("KORONA_{}", key.to_uppercase())).ok()
    }

    pub fn ready() {}
    pub fn sync(_json: &str) {}
    pub fn publish_state(_json: &str) {}
    pub fn take_actions() -> Vec<(i32, i32)> {
        Vec::new()
    }
    pub fn take_debug_cmds() -> Vec<DebugCmd> {
        Vec::new()
    }
    pub fn focused() -> Option<(i32, i32)> {
        None
    }
    pub fn dark_mode() -> bool {
        false
    }
    pub fn open_settings_tab(_tab: i32) -> bool {
        false
    }
    pub fn is_web() -> bool {
        false
    }
    pub fn take_theme_update() -> Option<i32> {
        None
    }
    pub fn notify_muted(_muted: bool) {}
    pub fn take_audio_update() -> Option<(bool, f32)> {
        None
    }
    pub fn input_bits() -> u32 {
        0
    }
    pub fn take_shoot_trigger() -> bool {
        false
    }
    pub fn reduced_motion() -> bool {
        false
    }
}

pub use imp::{
    dark_mode, focused, input_bits, is_web, notify_muted, open_settings_tab, publish_state,
    query_int, ready, reduced_motion, store_get, store_remove, store_set, sync, take_actions,
    take_audio_update, take_debug_cmds, take_shoot_trigger, take_theme_update,
};

pub fn push_json_str(out: &mut String, s: &str) {
    out.push('"');
    for ch in s.chars() {
        match ch {
            '"' => out.push_str("\\\""),
            '\\' => out.push_str("\\\\"),
            '\n' => out.push_str("\\n"),
            '\r' => out.push_str("\\r"),
            '\t' => out.push_str("\\t"),
            c if (c as u32) < 0x20 => {}
            c => out.push(c),
        }
    }
    out.push('"');
}
