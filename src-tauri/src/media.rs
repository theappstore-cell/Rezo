// Now-playing and transport controls of whatever app Windows lists as the current media session (Spotify, a
// browser, the Media Player…), through the System Media Transport Controls.
//
// One thread makes every call to Windows, one at a time, with a single session manager kept for good: each manager
// created and released next to a media session stays subscribed inside Windows, unseen, until this process exits.
// Asking for one at each poll left more and more of them, which all woke up at the next pause or track change and
// buried explorer.exe, the host of the sessions, under threads.
//
// Nothing runs by itself: Windows is asked only when the interface asks, and at most once per `FRESH`, whatever the
// number of windows and widgets.
use std::sync::{Arc, OnceLock};
use std::time::{Duration, Instant};

use anyhow::{bail, Result};
use parking_lot::{Condvar, Mutex};
use serde::Serialize;
use tokio::sync::{oneshot, watch};

// A reading younger than this answers every window (they poll every 1.5 s).
const FRESH: Duration = Duration::from_millis(1200);
// How long a window waits for a new reading, then how long the previous one stays shown if Windows does not answer.
const READ_WAIT: Duration = Duration::from_secs(1);
const STALE: Duration = Duration::from_secs(10);
const COMMAND_WAIT: Duration = Duration::from_secs(5);

#[derive(Serialize, Clone, Default, Debug, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct MediaState {
    pub available: bool,
    pub app: String,
    pub title: String,
    pub artist: String,
    pub playing: bool,
    pub position_ms: u64,
    pub duration_ms: u64,
    pub can_seek: bool,
    pub can_next: bool,
    pub can_previous: bool,
}

impl MediaState {
    // The same state `age` later: the position has moved on if it is playing.
    fn aged(&self, age: Duration) -> Self {
        let mut s = self.clone();
        if s.playing {
            s.position_ms += age.as_millis() as u64;
            if s.duration_ms > 0 {
                s.position_ms = s.position_ms.min(s.duration_ms);
            }
        }
        s
    }
}

// "SpotifyAB.SpotifyMusic_zpdnekdrzrea0!Spotify", "Spotify.exe", "MSEdge" -> a short display name.
pub fn app_name(aumid: &str) -> String {
    let s = aumid.rsplit('!').next().unwrap_or(aumid);
    let s = s.strip_suffix(".exe").or_else(|| s.strip_suffix(".EXE")).unwrap_or(s);
    s.rsplit('.').next().unwrap_or(s).to_string()
}

// What the media thread talks to: the Windows sessions, or a fake one in tests.
trait Source: Send + 'static {
    fn read(&mut self) -> Result<MediaState>;
    fn command(&mut self, cmd: &str, position_ms: Option<u64>) -> Result<()>;
}

struct Job {
    cmd: String,
    position_ms: Option<u64>,
    reply: oneshot::Sender<Result<()>>,
}

#[derive(Default)]
struct Inner {
    last: Option<(Instant, MediaState)>,
    read: bool,
    job: Option<Job>,
}

impl Inner {
    fn last_within(&self, age: Duration) -> Option<MediaState> {
        self.last.as_ref().filter(|(at, _)| at.elapsed() < age).map(|(at, s)| s.aged(at.elapsed()))
    }
}

struct Service {
    inner: Mutex<Inner>,
    wake: Condvar,
    readings: watch::Sender<u64>,
}

impl Service {
    fn start(source: impl Source) -> Arc<Self> {
        let s = Arc::new(Self { inner: Mutex::default(), wake: Condvar::new(), readings: watch::Sender::new(0) });
        let me = s.clone();
        std::thread::Builder::new().name("rezo-media".into()).spawn(move || me.run(source)).expect("fil multimédia");
        s
    }

    fn run(&self, mut source: impl Source) {
        loop {
            let job = {
                let mut g = self.inner.lock();
                while !g.read && g.job.is_none() {
                    self.wake.wait(&mut g);
                }
                g.job.take()
            };
            match job {
                // Its caller gave up waiting: pausing the music long after the click would only surprise.
                Some(job) if job.reply.is_closed() => {}
                Some(job) => {
                    let r = source.command(&job.cmd, job.position_ms);
                    self.inner.lock().last = None;
                    let _ = job.reply.send(r);
                }
                None => {
                    let state = source.read().unwrap_or_default();
                    let mut g = self.inner.lock();
                    g.last = Some((Instant::now(), state));
                    g.read = false;
                    drop(g);
                    self.readings.send_modify(|n| *n += 1);
                }
            }
        }
    }

    fn last_known(&self) -> MediaState {
        self.inner.lock().last_within(STALE).unwrap_or_default()
    }

    async fn state(&self) -> MediaState {
        let mut reading = self.readings.subscribe();
        {
            let mut g = self.inner.lock();
            if let Some(s) = g.last_within(FRESH) {
                return s;
            }
            g.read = true;
            self.wake.notify_one();
        }
        let _ = tokio::time::timeout(READ_WAIT, reading.changed()).await;
        self.last_known()
    }

    async fn command(&self, cmd: &str, position_ms: Option<u64>) -> Result<()> {
        let (reply, answer) = oneshot::channel();
        {
            let mut g = self.inner.lock();
            if g.job.as_ref().map_or(false, |j| !j.reply.is_closed()) {
                bail!("Windows n'a pas encore répondu à la commande précédente");
            }
            g.job = Some(Job { cmd: cmd.into(), position_ms, reply });
            self.wake.notify_one();
        }
        match tokio::time::timeout(COMMAND_WAIT, answer).await {
            Ok(Ok(r)) => r,
            _ => bail!("Windows ne répond pas aux commandes de lecture"),
        }
    }
}

fn service() -> &'static Service {
    static SERVICE: OnceLock<Arc<Service>> = OnceLock::new();
    SERVICE.get_or_init(|| Service::start(imp::Player::default()))
}

pub async fn state() -> MediaState {
    service().state().await
}

// The last reading, without asking Windows for a new one.
pub fn last_known() -> MediaState {
    service().last_known()
}

pub async fn command(cmd: &str, position_ms: Option<u64>) -> Result<()> {
    service().command(cmd, position_ms).await
}

#[cfg(windows)]
mod imp {
    use std::sync::mpsc::{channel, Receiver, RecvTimeoutError};
    use std::time::{Duration, Instant};

    use anyhow::{bail, Result};
    use windows::core::HRESULT;
    use windows::Media::Control::{
        GlobalSystemMediaTransportControlsSession as Session, GlobalSystemMediaTransportControlsSessionManager as Manager,
        GlobalSystemMediaTransportControlsSessionPlaybackStatus as Status,
    };
    use windows::Win32::Foundation::{CO_E_OBJNOTCONNECTED, RPC_E_DISCONNECTED, RPC_E_SERVER_DIED, RPC_E_SERVER_DIED_DNE};
    use windows::Win32::System::Com::{CoInitializeEx, COINIT_MULTITHREADED};
    use windows::Win32::UI::WindowsAndMessaging::{GetShellWindow, GetWindowThreadProcessId};

    use super::{app_name, MediaState, Source};

    // Pause between two attempts to reach the host of the sessions, doubled after each one.
    const RETRY_MIN: Duration = Duration::from_secs(5);
    const RETRY_MAX: Duration = Duration::from_secs(300);

    // RPC_S_SERVER_UNAVAILABLE, RPC_S_CALL_FAILED and RPC_S_CALL_FAILED_DNE as HRESULT.
    const RPC_FAILURES: [HRESULT; 3] = [HRESULT(0x800706BA_u32 as i32), HRESULT(0x800706BE_u32 as i32), HRESULT(0x800706BF_u32 as i32)];

    // 100 ns ticks since 1601, the clock of WinRT DateTime.
    fn now_ticks() -> i64 {
        let unix = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_nanos() / 100).unwrap_or(0) as i64;
        unix + 116_444_736_000_000_000
    }

    // explorer.exe, which hosts the sessions on Windows 10; 0 while it restarts.
    fn shell_pid() -> u32 {
        let mut pid = 0;
        unsafe { GetWindowThreadProcessId(GetShellWindow(), Some(&mut pid)) };
        pid
    }

    fn host_gone(e: &anyhow::Error) -> bool {
        e.downcast_ref::<windows::core::Error>().map_or(false, |e| {
            [RPC_E_DISCONNECTED, RPC_E_SERVER_DIED, RPC_E_SERVER_DIED_DNE, CO_E_OBJNOTCONNECTED].contains(&e.code()) || RPC_FAILURES.contains(&e.code())
        })
    }

    // Waits for one asynchronous answer. Giving up early would leave it running while the next call starts, so the
    // only other way out is a host that no longer exists.
    fn wait<T>(answer: Receiver<windows::core::Result<T>>, host: u32) -> Result<T> {
        loop {
            match answer.recv_timeout(Duration::from_secs(1)) {
                Ok(r) => return Ok(r?),
                Err(RecvTimeoutError::Timeout) if shell_pid() == host => {}
                Err(_) => return Err(windows::core::Error::from(RPC_E_DISCONNECTED).into()),
            }
        }
    }

    macro_rules! answer {
        ($op:expr, $host:expr) => {{
            let (tx, rx) = channel();
            $op.when(move |r| {
                let _ = tx.send(r);
            })?;
            wait(rx, $host)?
        }};
    }

    struct Host {
        manager: Manager,
        shell: u32,
        since: Instant,
    }

    #[derive(Default)]
    pub struct Player {
        host: Option<Host>,
        had_shell: bool,
        retry_at: Option<Instant>,
        pause: Duration,
    }

    impl Player {
        fn lost(&mut self) {
            if let Some(h) = self.host.take() {
                log::info!("contrôles de lecture : l'hôte Windows des sessions a disparu, reconnexion à la prochaine demande");
                if h.since.elapsed() > RETRY_MAX {
                    self.pause = Duration::ZERO;
                }
            }
        }

        // The one manager of this process. Creating another is for a host that is gone only, and never in a tight loop.
        fn manager(&mut self) -> Result<(Manager, u32)> {
            let shell = shell_pid();
            if self.host.as_ref().map_or(false, |h| h.shell != shell) {
                self.lost();
            }
            if let Some(h) = &self.host {
                return Ok((h.manager.clone(), h.shell));
            }
            if (shell == 0 && self.had_shell) || self.retry_at.map_or(false, |t| Instant::now() < t) {
                bail!("sessions multimédia indisponibles");
            }
            self.had_shell |= shell != 0;
            self.pause = (self.pause * 2).clamp(RETRY_MIN, RETRY_MAX);
            self.retry_at = Some(Instant::now() + self.pause);
            unsafe {
                let _ = CoInitializeEx(None, COINIT_MULTITHREADED);
            }
            let manager: Manager = answer!(Manager::RequestAsync()?, shell);
            self.host = Some(Host { manager: manager.clone(), shell, since: Instant::now() });
            Ok((manager, shell))
        }

        fn session(&mut self) -> Result<Option<(Session, u32)>> {
            let (manager, shell) = self.manager()?;
            match manager.GetCurrentSession() {
                Ok(s) => Ok(Some((s, shell))),
                // No error code: Windows answered that nothing is playing.
                Err(e) if e.code().is_ok() => Ok(None),
                Err(e) => Err(e.into()),
            }
        }

        fn read_session(&mut self) -> Result<MediaState> {
            let Some((s, shell)) = self.session()? else { return Ok(MediaState::default()) };
            let props = answer!(s.TryGetMediaPropertiesAsync()?, shell);
            let info = s.GetPlaybackInfo()?;
            let timeline = s.GetTimelineProperties()?;
            let controls = info.Controls()?;
            let playing = info.PlaybackStatus()? == Status::Playing;
            let ms = |ticks: i64| (ticks.max(0) / 10_000) as u64;
            let duration_ms = ms(timeline.EndTime()?.Duration);
            let mut position_ms = ms(timeline.Position()?.Duration);
            // The position is a snapshot taken at LastUpdatedTime: carry it forward while playing.
            if playing {
                let updated = timeline.LastUpdatedTime()?.UniversalTime;
                let now = now_ticks();
                if updated > 0 && now > updated {
                    position_ms += ms(now - updated);
                }
            }
            if duration_ms > 0 {
                position_ms = position_ms.min(duration_ms);
            }
            Ok(MediaState {
                available: true,
                app: app_name(&s.SourceAppUserModelId()?.to_string()),
                title: props.Title()?.to_string(),
                artist: props.Artist()?.to_string(),
                playing,
                position_ms,
                duration_ms,
                can_seek: controls.IsPlaybackPositionEnabled()? && duration_ms > 0,
                can_next: controls.IsNextEnabled()?,
                can_previous: controls.IsPreviousEnabled()?,
            })
        }

        fn run_command(&mut self, cmd: &str, position_ms: Option<u64>) -> Result<()> {
            let Some((s, shell)) = self.session()? else { bail!("aucune lecture en cours") };
            let accepted = match cmd {
                "toggle" => answer!(s.TryTogglePlayPauseAsync()?, shell),
                "next" => answer!(s.TrySkipNextAsync()?, shell),
                "previous" => answer!(s.TrySkipPreviousAsync()?, shell),
                "seek" => answer!(s.TryChangePlaybackPositionAsync(position_ms.unwrap_or(0) as i64 * 10_000)?, shell),
                _ => bail!("commande inconnue : {cmd}"),
            };
            if !accepted {
                bail!("le lecteur a refusé la commande");
            }
            Ok(())
        }

        fn checked<T>(&mut self, r: Result<T>) -> Result<T> {
            if r.as_ref().is_err_and(host_gone) {
                self.lost();
            }
            r
        }
    }

    impl Source for Player {
        fn read(&mut self) -> Result<MediaState> {
            let r = self.read_session();
            self.checked(r)
        }

        fn command(&mut self, cmd: &str, position_ms: Option<u64>) -> Result<()> {
            let r = self.run_command(cmd, position_ms);
            self.checked(r)
        }
    }
}

#[cfg(not(windows))]
mod imp {
    use super::{MediaState, Source};

    #[derive(Default)]
    pub struct Player;

    impl Source for Player {
        fn read(&mut self) -> anyhow::Result<MediaState> {
            Ok(MediaState::default())
        }

        fn command(&mut self, _cmd: &str, _position_ms: Option<u64>) -> anyhow::Result<()> {
            anyhow::bail!("contrôle de la lecture indisponible sur ce système")
        }
    }
}

#[cfg(test)]
mod tests {
    use std::sync::atomic::{AtomicBool, AtomicU32, Ordering};

    use super::*;

    // A player that counts the calls it gets, how many run at once, and can stop answering.
    #[derive(Default)]
    struct Calls {
        reads: AtomicU32,
        commands: AtomicU32,
        running: AtomicU32,
        overlap: AtomicBool,
        stuck: AtomicBool,
    }

    struct Fake(Arc<Calls>);

    impl Fake {
        fn call(&self, n: &AtomicU32) {
            n.fetch_add(1, Ordering::SeqCst);
            if self.0.running.fetch_add(1, Ordering::SeqCst) > 0 {
                self.0.overlap.store(true, Ordering::SeqCst);
            }
            std::thread::sleep(Duration::from_millis(20));
            while self.0.stuck.load(Ordering::SeqCst) {
                std::thread::sleep(Duration::from_millis(5));
            }
            self.0.running.fetch_sub(1, Ordering::SeqCst);
        }
    }

    impl Source for Fake {
        fn read(&mut self) -> Result<MediaState> {
            self.call(&self.0.reads);
            let n = self.0.reads.load(Ordering::SeqCst);
            Ok(MediaState { available: true, title: format!("{n}"), playing: true, duration_ms: 60_000, ..Default::default() })
        }

        fn command(&mut self, _cmd: &str, _position_ms: Option<u64>) -> Result<()> {
            self.call(&self.0.commands);
            Ok(())
        }
    }

    fn fake() -> (Arc<Service>, Arc<Calls>) {
        let calls = Arc::new(Calls::default());
        (Service::start(Fake(calls.clone())), calls)
    }

    #[tokio::test]
    async fn many_windows_share_one_reading_and_calls_never_overlap() {
        let (s, calls) = fake();
        assert_eq!(s.last_known(), MediaState::default());
        assert_eq!(calls.reads.load(Ordering::SeqCst), 0, "nothing is read before someone asks");
        let all = futures_util::future::join_all((0..50).map(|_| s.state())).await;
        assert!(all.iter().all(|m| m.title == "1"));
        for _ in 0..200 {
            assert_eq!(s.state().await.title, "1");
        }
        assert_eq!(calls.reads.load(Ordering::SeqCst), 1);

        // A command makes the next reading a new one, so its effect shows.
        let (a, b) = tokio::join!(s.command("next", None), s.state());
        assert!(a.is_ok() && b.available);
        assert_eq!(s.state().await.title, "2");
        assert!(!calls.overlap.load(Ordering::SeqCst));
    }

    #[tokio::test]
    async fn a_host_that_does_not_answer_gets_one_call_only() {
        let (s, calls) = fake();
        assert_eq!(s.state().await.title, "1");
        calls.stuck.store(true, Ordering::SeqCst);
        let stuck = s.command("toggle", None);
        tokio::pin!(stuck);
        assert!(tokio::time::timeout(Duration::from_millis(100), &mut stuck).await.is_err());

        // Windows keep asking and get the last reading back within the wait; a second click waits behind the first.
        tokio::time::sleep(FRESH).await;
        let t = Instant::now();
        let shown = futures_util::future::join_all((0..20).map(|_| s.state())).await;
        assert!(t.elapsed() >= READ_WAIT && t.elapsed() < READ_WAIT + Duration::from_millis(500));
        assert!(shown.iter().all(|m| m.title == "1"));
        assert!(tokio::time::timeout(Duration::from_millis(50), s.command("next", None)).await.is_err());
        assert_eq!((calls.reads.load(Ordering::SeqCst), calls.commands.load(Ordering::SeqCst)), (1, 1));

        // It answers again: the first command ends, the one whose caller gave up is dropped.
        calls.stuck.store(false, Ordering::SeqCst);
        assert!(stuck.await.is_ok());
        assert_eq!(s.state().await.title, "2");
        assert_eq!(calls.commands.load(Ordering::SeqCst), 1);
        assert!(!calls.overlap.load(Ordering::SeqCst));
    }

    #[test]
    fn a_kept_reading_moves_on_while_playing() {
        let s = MediaState { playing: true, position_ms: 1000, duration_ms: 1500, ..Default::default() };
        assert_eq!(s.aged(Duration::from_millis(300)).position_ms, 1300);
        assert_eq!(s.aged(Duration::from_secs(9)).position_ms, 1500);
        let live = MediaState { duration_ms: 0, ..s.clone() };
        assert_eq!(live.aged(Duration::from_secs(9)).position_ms, 10_000);
        let paused = MediaState { playing: false, ..s };
        assert_eq!(paused.aged(Duration::from_secs(9)).position_ms, 1000);
    }

    #[test]
    fn app_names_are_short() {
        assert_eq!(super::app_name("SpotifyAB.SpotifyMusic_zpdnekdrzrea0!Spotify"), "Spotify");
        assert_eq!(super::app_name("Spotify.exe"), "Spotify");
        assert_eq!(super::app_name("Microsoft.ZuneMusic_8wekyb3d8bbwe!Microsoft.ZuneMusic"), "ZuneMusic");
        assert_eq!(super::app_name("MSEdge"), "MSEdge");
    }

    #[test]
    #[ignore]
    fn live_state() {
        // cargo test -- --ignored live_state: reads the current Windows media session.
        println!("PROBE {:?}", imp::Player::default().read());
    }

    // Reads Windows directly, without the kept reading: as many calls as the measurement asks for.
    #[cfg(windows)]
    fn read_state() -> MediaState {
        thread_local!(static PLAYER: std::cell::RefCell<imp::Player> = Default::default());
        PLAYER.with(|p| p.borrow_mut().read()).unwrap_or_default()
    }

    // What the media calls leave behind: threads and handles here and in explorer.exe (which hosts the media
    // sessions on Windows 10), and ALPC messages waiting in the kernel (pool tag "AlMs"). The threads of every other
    // program are followed too: players and browsers talk to the same host and can freeze with it.
    #[cfg(windows)]
    mod probe {
        use std::collections::HashMap;

        use windows::Win32::Foundation::{CloseHandle, FILETIME};
        use windows::Win32::System::Diagnostics::ToolHelp::{
            CreateToolhelp32Snapshot, Process32FirstW, Process32NextW, PROCESSENTRY32W, TH32CS_SNAPPROCESS,
        };
        use windows::Win32::System::Threading::{GetProcessHandleCount, GetProcessTimes, OpenProcess, PROCESS_QUERY_LIMITED_INFORMATION};
        use windows::Win32::UI::WindowsAndMessaging::{GetShellWindow, GetWindowThreadProcessId};

        #[link(name = "ntdll")]
        extern "system" {
            fn NtQuerySystemInformation(class: i32, buf: *mut u8, len: u32, ret: *mut u32) -> i32;
        }

        pub struct Sample {
            pub handles: i64,
            pub cpu_ms: f64,
            pub shell_handles: i64,
            pub shell_cpu_ms: f64,
            pub alpc: i64,
            me: u32,
            shell: u32,
            threads: HashMap<u32, (String, i64)>,
        }

        impl Sample {
            pub fn threads(&self) -> i64 {
                self.threads.get(&self.me).map_or(0, |t| t.1)
            }

            pub fn shell_threads(&self) -> i64 {
                self.threads.get(&self.shell).map_or(0, |t| t.1)
            }

            // The other program that gained the most threads since `first`.
            pub fn worst_other(&self, first: &Sample) -> (String, i64) {
                self.threads
                    .iter()
                    .filter(|(pid, _)| **pid != self.me && **pid != self.shell)
                    .filter_map(|(pid, (name, n))| first.threads.get(pid).map(|f| (name.clone(), n - f.1)))
                    .max_by_key(|o| o.1)
                    .unwrap_or_default()
            }
        }

        fn all_threads() -> HashMap<u32, (String, i64)> {
            let mut out = HashMap::new();
            unsafe {
                let snap = CreateToolhelp32Snapshot(TH32CS_SNAPPROCESS, 0).unwrap();
                let mut e = PROCESSENTRY32W { dwSize: std::mem::size_of::<PROCESSENTRY32W>() as u32, ..Default::default() };
                let mut more = Process32FirstW(snap, &mut e).is_ok();
                while more {
                    let len = e.szExeFile.iter().position(|c| *c == 0).unwrap_or(0);
                    out.insert(e.th32ProcessID, (String::from_utf16_lossy(&e.szExeFile[..len]), e.cntThreads as i64));
                    more = Process32NextW(snap, &mut e).is_ok();
                }
                let _ = CloseHandle(snap);
            }
            out
        }

        // Open handles and CPU time used so far (ms).
        fn usage_of(pid: u32) -> (i64, f64) {
            unsafe {
                let Ok(h) = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, false, pid) else { return (-1, 0.0) };
                let (mut n, mut t) = (0, [FILETIME::default(); 4]);
                let _ = GetProcessHandleCount(h, &mut n);
                let [created, exited, kernel, user] = &mut t;
                let _ = GetProcessTimes(h, created, exited, kernel, user);
                let _ = CloseHandle(h);
                let ms = |f: FILETIME| ((f.dwHighDateTime as u64) << 32 | f.dwLowDateTime as u64) as f64 / 10_000.0;
                (n as i64, ms(t[2]) + ms(t[3]))
            }
        }

        // SystemPoolTagInformation (22): a count, then 40-byte entries (tag, paged allocs/frees/bytes, non-paged ones).
        fn alpc_messages() -> i64 {
            let mut buf = vec![0u8; 1 << 21];
            let mut need = 0;
            while unsafe { NtQuerySystemInformation(22, buf.as_mut_ptr(), buf.len() as u32, &mut need) } == 0xC000_0004u32 as i32 {
                buf.resize((need as usize).max(buf.len() * 2), 0);
            }
            let u = |at: usize| u32::from_le_bytes(buf[at..at + 4].try_into().unwrap());
            (0..u(0) as usize).map(|i| 8 + i * 40).find(|at| &buf[*at..*at + 4] == b"AlMs").map_or(-1, |at| u(at + 4).wrapping_sub(u(at + 8)) as i64)
        }

        pub fn sample() -> Sample {
            let me = std::process::id();
            let mut shell = 0;
            unsafe { GetWindowThreadProcessId(GetShellWindow(), Some(&mut shell)) };
            let ((handles, cpu_ms), (shell_handles, shell_cpu_ms)) = (usage_of(me), usage_of(shell));
            Sample { handles, cpu_ms, shell_handles, shell_cpu_ms, alpc: alpc_messages(), me, shell, threads: all_threads() }
        }
    }

    // cargo test --lib -- --ignored --nocapture live_leak
    // Reads the media state REZO_LEAK_CALLS times (300) while a player is open, waits REZO_LEAK_WAIT seconds (2), then
    // watches for REZO_LEAK_WATCH seconds (15) while the playback is paused, resumed or skipped: whatever the calls
    // left behind wakes up at each change and shows as CPU time, long before threads pile up. Stops by itself when
    // explorer.exe gains more than REZO_LEAK_STOP threads (500), or when another program follows it.
    #[cfg(windows)]
    #[test]
    #[ignore]
    fn live_leak() {
        let env = |k: &str, d: i64| std::env::var(k).ok().and_then(|v| v.parse().ok()).unwrap_or(d);
        let (calls, wait, watch, stop) = (env("REZO_LEAK_CALLS", 300), env("REZO_LEAK_WAIT", 2), env("REZO_LEAK_WATCH", 15), env("REZO_LEAK_STOP", 500));
        let first = probe::sample();
        let start = std::time::Instant::now();
        println!(
            "start: {} threads, {} handles; explorer.exe {} threads, {} handles; ALPC {}",
            first.threads(),
            first.handles,
            first.shell_threads(),
            first.shell_handles,
            first.alpc
        );
        println!("media {:?}", read_state());
        let report = |step: String| {
            let s = probe::sample();
            let other = s.worst_other(&first);
            let shell = s.shell_threads() - first.shell_threads();
            println!(
                "{:6.1}s {step:>10} | here: threads {:+5} handles {:+6} | explorer: threads {shell:+5} handles {:+6} | ALPC {:+7} | {} {:+}",
                start.elapsed().as_secs_f32(),
                s.threads() - first.threads(),
                s.handles - first.handles,
                s.shell_handles - first.shell_handles,
                s.alpc - first.alpc,
                other.0,
                other.1
            );
            let over = shell > stop || (shell > 50 && other.1 > 50);
            if over {
                println!("STOP: too many threads gained");
            }
            over
        };
        for n in 1..=calls {
            read_state();
            if n % (calls / 5).max(1) == 0 && report(format!("{n} calls")) {
                break;
            }
        }
        std::thread::sleep(std::time::Duration::from_secs(wait as u64));
        let (a, t) = (probe::sample(), std::time::Instant::now());
        for s in 1..=watch {
            std::thread::sleep(std::time::Duration::from_secs(1));
            if s % 5 == 0 && report(format!("watch {s}")) {
                break;
            }
        }
        let (b, secs) = (probe::sample(), t.elapsed().as_secs_f64());
        println!(
            "RESULT {calls} calls, then CPU while only the player changes: here {:.1} ms/s, explorer {:.1} ms/s",
            (b.cpu_ms - a.cpu_ms) / secs,
            (b.shell_cpu_ms - a.shell_cpu_ms) / secs
        );
    }
}
