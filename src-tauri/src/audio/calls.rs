// Notices a voice call from the programs that are using a microphone, so the music can be lowered meanwhile.
use std::time::{Duration, Instant};

#[cfg_attr(not(windows), allow(dead_code))]
const POLL: Duration = Duration::from_secs(1);
// A call that drops and reconnects, or changes microphone, does not bring the music back in between.
const HOLD: Duration = Duration::from_secs(3);

// Only programs made for talking: noise filters, recorders and voice assistants can keep a microphone open all day.
// An empty name stands for an application that cannot be told from its program (Teams and WhatsApp use WebView2).
const CALL_APPS: &[(&str, &str)] = &[
    ("discord", "Discord"),
    ("discordptb", "Discord"),
    ("discordcanary", "Discord"),
    ("vesktop", "Discord"),
    ("ms-teams", "Teams"),
    ("teams", "Teams"),
    ("msedgewebview2", ""),
    ("zoom", "Zoom"),
    ("whatsapp", "WhatsApp"),
    ("whatsapp.root", "WhatsApp"),
    ("skype", "Skype"),
    ("lync", "Skype"),
    ("slack", "Slack"),
    ("signal", "Signal"),
    ("telegram", "Telegram"),
    ("messenger", "Messenger"),
    ("viber", "Viber"),
    ("element", "Element"),
    ("webex", "Webex"),
    ("ciscocollabhost", "Webex"),
    ("ts3client_win64", "TeamSpeak"),
    ("teamspeak", "TeamSpeak"),
    ("mumble", "Mumble"),
    ("phoneexperiencehost", "Mobile connecté"),
    ("chrome", "Chrome"),
    ("msedge", "Edge"),
    ("brave", "Brave"),
    ("firefox", "Firefox"),
    ("opera", "Opera"),
    ("vivaldi", "Vivaldi"),
];

#[cfg_attr(not(windows), allow(dead_code))]
fn call_app(exe_path: &str) -> Option<&'static str> {
    let file = exe_path.rsplit(['\\', '/']).next()?.to_lowercase();
    let stem = file.strip_suffix(".exe").unwrap_or(&file);
    CALL_APPS.iter().find(|(exe, _)| *exe == stem).map(|(_, name)| *name)
}

// Turns what each check sees into "a call started" and "the call is over".
#[cfg_attr(not(windows), allow(dead_code))]
#[derive(Default)]
struct CallState {
    app: Option<&'static str>,
    last_seen: Option<Instant>,
}

#[cfg_attr(not(windows), allow(dead_code))]
impl CallState {
    // Some(..) when the state changes: the application in a call, or None once it is over.
    fn update(&mut self, seen: Option<&'static str>, now: Instant) -> Option<Option<&'static str>> {
        if seen.is_some() {
            self.last_seen = Some(now);
        } else if self.last_seen.map_or(false, |t| now.duration_since(t) < HOLD) {
            return None;
        }
        if seen == self.app {
            return None;
        }
        self.app = seen;
        Some(seen)
    }
}

#[cfg(windows)]
pub use imp::Watcher;

#[cfg(not(windows))]
pub struct Watcher;

#[cfg(not(windows))]
impl Watcher {
    pub fn new(_: impl Fn(Option<&'static str>) + Send + 'static) -> Self {
        Watcher
    }
    pub fn enable(&self, _: bool) {}
}

#[cfg(windows)]
mod imp {
    use super::*;
    use std::collections::HashMap;
    use std::sync::atomic::{AtomicBool, Ordering};
    use std::sync::Arc;
    use std::thread::{self, Thread};

    use anyhow::Result;
    use parking_lot::Mutex;
    use windows::core::Interface;
    use windows::Win32::Media::Audio::{
        eCapture, AudioSessionStateActive, IAudioSessionControl2, IAudioSessionManager2, IMMDevice, IMMDeviceEnumerator, MMDeviceEnumerator,
        DEVICE_STATE_ACTIVE,
    };
    use windows::Win32::System::Com::{CoCreateInstance, CoInitializeEx, CLSCTX_ALL, COINIT_MULTITHREADED};

    use crate::audio::sessions::exe_of_pid;

    type OnChange = Box<dyn Fn(Option<&'static str>) + Send>;

    // One thread, started the first time it is needed and asleep whenever there is nothing to watch.
    pub struct Watcher {
        on: Arc<AtomicBool>,
        idle: Mutex<Option<OnChange>>,
        thread: Mutex<Option<Thread>>,
    }

    impl Watcher {
        pub fn new(on_change: impl Fn(Option<&'static str>) + Send + 'static) -> Self {
            Self { on: Arc::new(AtomicBool::new(false)), idle: Mutex::new(Some(Box::new(on_change))), thread: Mutex::new(None) }
        }

        pub fn enable(&self, on: bool) {
            if self.on.swap(on, Ordering::AcqRel) == on {
                return;
            }
            let mut thread = self.thread.lock();
            if let Some(t) = &*thread {
                t.unpark();
            } else if let Some(cb) = self.idle.lock().take() {
                let on = self.on.clone();
                match thread::Builder::new().name("rezo-calls".into()).spawn(move || watch(on, cb)) {
                    Ok(j) => *thread = Some(j.thread().clone()),
                    Err(e) => log::warn!("détection des appels impossible : {e}"),
                }
            }
        }
    }

    fn watch(on: Arc<AtomicBool>, on_change: OnChange) {
        let mut probe: Option<Probe> = None;
        let mut state = CallState::default();
        let mut failed = false;
        loop {
            if !on.load(Ordering::Acquire) {
                if state.app.is_some() {
                    on_change(None);
                }
                state = CallState::default();
                probe = None;
                thread::park();
                continue;
            }
            if probe.is_none() {
                probe = Probe::new().ok();
            }
            let seen = match probe.as_mut().map(|p| p.call()) {
                Some(Ok(app)) => {
                    failed = false;
                    app
                }
                other => {
                    // The audio service may have restarted: start again from a new enumerator.
                    if !failed {
                        log::warn!("détection des appels : {}", other.and_then(|r| r.err()).map_or("service audio injoignable".into(), |e| e.to_string()));
                        failed = true;
                    }
                    probe = None;
                    None
                }
            };
            if let Some(change) = state.update(seen, Instant::now()) {
                on_change(change);
            }
            thread::park_timeout(POLL);
        }
    }

    struct Probe {
        en: IMMDeviceEnumerator,
        // Programs holding a microphone at the last check, so each one is looked up only once.
        known: HashMap<u32, Option<&'static str>>,
    }

    impl Probe {
        fn new() -> Result<Probe> {
            unsafe {
                let _ = CoInitializeEx(None, COINIT_MULTITHREADED);
                Ok(Probe { en: CoCreateInstance(&MMDeviceEnumerator, None, CLSCTX_ALL)?, known: HashMap::new() })
            }
        }

        // Every microphone counts, not only the default one: call apps let the user pick another.
        fn call(&mut self) -> Result<Option<&'static str>> {
            let mut now = HashMap::new();
            unsafe {
                let devices = self.en.EnumAudioEndpoints(eCapture, DEVICE_STATE_ACTIVE)?;
                for i in 0..devices.GetCount()? {
                    // A microphone unplugged in the meantime is skipped.
                    let Ok(pids) = devices.Item(i).map_err(anyhow::Error::from).and_then(|d| Self::active_pids(&d)) else { continue };
                    for pid in pids {
                        let app = self.known.get(&pid).copied().unwrap_or_else(|| exe_of_pid(pid).and_then(|exe| call_app(&exe)));
                        now.insert(pid, app);
                    }
                }
            }
            self.known = now;
            // A named application first, and always the same one when several are open.
            Ok(self.known.values().flatten().copied().max_by_key(|name| (!name.is_empty(), std::cmp::Reverse(*name))))
        }

        unsafe fn active_pids(device: &IMMDevice) -> Result<Vec<u32>> {
            let manager: IAudioSessionManager2 = device.Activate(CLSCTX_ALL, None)?;
            let sessions = manager.GetSessionEnumerator()?;
            let mut pids = vec![];
            for i in 0..sessions.GetCount()? {
                let Ok(session) = sessions.GetSession(i) else { continue };
                if session.GetState() != Ok(AudioSessionStateActive) {
                    continue;
                }
                if let Ok(pid) = session.cast::<IAudioSessionControl2>().and_then(|s| s.GetProcessId()) {
                    pids.push(pid);
                }
            }
            Ok(pids)
        }
    }

    // cargo test --lib -- --ignored --nocapture live_calls
    // Checks the microphones 600 times (ten minutes of watching) and compares the handles before and after.
    #[test]
    #[ignore]
    fn live_calls() {
        use windows::Win32::System::Threading::{GetCurrentProcess, GetProcessHandleCount};
        let handles = || {
            let mut n = 0u32;
            unsafe { GetProcessHandleCount(GetCurrentProcess(), &mut n).unwrap() };
            n as i64
        };
        let mut probe = Probe::new().unwrap();
        for _ in 0..20 {
            probe.call().unwrap();
        }
        let (h0, t0) = (handles(), Instant::now());
        for _ in 0..600 {
            probe.call().unwrap();
            thread::sleep(Duration::from_millis(20));
        }
        let gained = handles() - h0;
        println!("600 checks in {:.1} s, handles {gained:+}, programs on a microphone: {:?}", t0.elapsed().as_secs_f32(), probe.known);
        assert!(gained.abs() < 20, "handles {gained:+}");
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_call_programs_count() {
        assert_eq!(call_app(r"C:\Users\x\AppData\Local\Discord\app-1.0\Discord.exe"), Some("Discord"));
        assert_eq!(call_app(r"C:\Program Files\Mozilla Firefox\firefox.exe"), Some("Firefox"));
        assert_eq!(call_app(r"C:\Program Files (x86)\Microsoft\EdgeWebView\msedgewebview2.exe"), Some(""));
        assert_eq!(call_app(r"C:\Program Files\obs-studio\bin\64bit\obs64.exe"), None);
        assert_eq!(call_app(r"C:\Tools\discord-helper.exe"), None);
        assert_eq!(call_app(""), None);
    }

    #[test]
    fn a_call_ends_only_after_a_few_quiet_seconds() {
        let t = Instant::now();
        let at = |s: u64| t + Duration::from_secs(s);
        let mut st = CallState::default();
        assert_eq!(st.update(None, at(0)), None);
        assert_eq!(st.update(Some("Discord"), at(1)), Some(Some("Discord")));
        assert_eq!(st.update(Some("Discord"), at(2)), None);
        assert_eq!(st.update(None, at(3)), None, "short gap");
        assert_eq!(st.update(Some("Discord"), at(4)), None);
        assert_eq!(st.update(Some("Zoom"), at(5)), Some(Some("Zoom")));
        assert_eq!(st.update(None, at(7)), None);
        assert_eq!(st.update(None, at(8)), Some(None));
        assert_eq!(st.update(None, at(9)), None);
    }
}
