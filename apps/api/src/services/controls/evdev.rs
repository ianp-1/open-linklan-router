use std::path::{Path, PathBuf};

use crate::redact::LogRing;
use crate::shim_exec::BinRunner;

use super::fsm::PhysicalKey;

pub const KEY_VOLUMEDOWN: u16 = 114;
pub const KEY_POWER: u16 = 116;
pub const KEY_WAKEUP: u16 = 143;

#[derive(Debug, Clone, Default)]
pub struct HardwareProbe {
    pub evdev_available: bool,
    pub uinput_available: bool,
    pub input_device: Option<PathBuf>,
}

/// Checks `/sys/class/leds/lcd-backlight/brightness` (`> 0`) under `sysfs_root`.
/// Defaults to `true` when the backlight sysfs node is absent (simulator / CI).
pub fn is_display_awake(sysfs_root: &Path) -> bool {
    let path = sysfs_root.join("class/leds/lcd-backlight/brightness");
    match std::fs::read_to_string(&path) {
        Ok(raw) => raw.trim().parse::<u32>().map(|v| v > 0).unwrap_or(true),
        Err(_) => true,
    }
}

pub async fn trigger_wake_display(
    grab: Option<&EvdevGrabHandle>,
    runner: &BinRunner,
    logs: &LogRing,
) {
    if grab.is_some_and(EvdevGrabHandle::emit_wakeup) {
        return;
    }
    if let Err(err) = runner.run("input", ["keyevent", "224"]).await {
        logs.push(
            "DEBUG",
            "controls",
            &format!("wake display fallback failed: {err}"),
        );
    }
}

pub async fn trigger_emergency_poweroff(runner: &BinRunner, logs: &LogRing) {
    logs.push(
        "WARN",
        "controls",
        "emergency 4s power hold detected; releasing grab and initiating clean shutdown",
    );
    match runner.run("svc", ["power", "shutdown"]).await {
        Ok(out) if out.status.success() => {
            logs.push("INFO", "controls", "svc power shutdown invoked");
        }
        Ok(out) => {
            logs.push(
                "WARN",
                "controls",
                &format!("svc power shutdown exited {:?}", out.status.code()),
            );
        }
        Err(err) => {
            logs.push(
                "WARN",
                "controls",
                &format!("svc power shutdown failed: {err}"),
            );
        }
    }
}

#[cfg(target_os = "linux")]
pub use linux::{probe_hardware, EvdevGrabHandle, GrabAttempt};

#[cfg(not(target_os = "linux"))]
pub use stub::{probe_hardware, EvdevGrabHandle, GrabAttempt};

#[cfg(target_os = "linux")]
mod linux {
    use std::fs::{self, File, OpenOptions};
    use std::io;
    use std::os::fd::{AsRawFd, OwnedFd};
    use std::os::unix::fs::OpenOptionsExt;
    use std::path::{Path, PathBuf};

    use tokio::io::unix::AsyncFd;

    use super::{HardwareProbe, PhysicalKey, KEY_POWER, KEY_VOLUMEDOWN, KEY_WAKEUP};

    pub(super) const EV_SYN: u16 = 0x00;
    pub(super) const EV_KEY: u16 = 0x01;
    pub(super) const SYN_REPORT: u16 = 0x00;
    const KEY_MAX: usize = 0x2ff;
    const KEY_BITS_LEN: usize = (KEY_MAX / 8) + 1;

    // Linux asm-generic/ioctl.h encodings (identical on aarch64 and x86_64).
    const EVIOCGRAB: u32 = 0x4004_4590;
    const EVIOCGNAME_128: u32 = (2 << 30) | (128 << 16) | ((b'E' as u32) << 8) | 0x06;
    const EVIOCGKEY_LEN: u32 =
        (2 << 30) | ((KEY_BITS_LEN as u32) << 16) | ((b'E' as u32) << 8) | 0x18;

    const UI_SET_EVBIT: u32 = 0x4004_5564;
    const UI_SET_KEYBIT: u32 = 0x4004_5565;
    const UI_DEV_CREATE: u32 = 0x0000_5501;
    const UI_DEV_DESTROY: u32 = 0x0000_5502;
    const UI_DEV_SETUP: u32 = (1 << 30) | (92 << 16) | ((b'U' as u32) << 8) | 0x03;

    #[repr(C)]
    struct UinputSetup {
        id: InputId,
        name: [u8; 80],
        ff_effects_max: u32,
    }

    #[repr(C)]
    struct InputId {
        bustype: u16,
        vendor: u16,
        product: u16,
        version: u16,
    }

    pub enum GrabAttempt {
        Acquired(EvdevGrabHandle),
        KeysHeld,
        Unavailable(String),
    }

    pub(super) struct UinputWakeDevice {
        fd: OwnedFd,
        created: bool,
    }

    impl UinputWakeDevice {
        fn try_create() -> Option<Self> {
            let file = OpenOptions::new()
                .write(true)
                .custom_flags(libc::O_NONBLOCK)
                .open("/dev/uinput")
                .ok()?;
            let fd: OwnedFd = file.into();
            let raw = fd.as_raw_fd();
            unsafe {
                if libc::ioctl(raw, UI_SET_EVBIT as _, libc::c_ulong::from(EV_KEY)) < 0
                    || libc::ioctl(raw, UI_SET_KEYBIT as _, libc::c_ulong::from(KEY_WAKEUP)) < 0
                {
                    return None;
                }
                let mut setup: UinputSetup = std::mem::zeroed();
                setup.id.bustype = 0x06; // BUS_VIRTUAL
                let label = b"linklan-controls-wake";
                setup.name[..label.len()].copy_from_slice(label);
                if libc::ioctl(raw, UI_DEV_SETUP as _, &setup) < 0
                    || libc::ioctl(raw, UI_DEV_CREATE as _) < 0
                {
                    return None;
                }
            }
            Some(Self { fd, created: true })
        }

        #[cfg(test)]
        pub(super) fn from_test_fd(fd: OwnedFd) -> Self {
            Self { fd, created: false }
        }

        pub(super) fn emit_wakeup(&self) -> bool {
            let events = [
                make_input_event(EV_KEY, KEY_WAKEUP, 1),
                make_input_event(EV_SYN, SYN_REPORT, 0),
                make_input_event(EV_KEY, KEY_WAKEUP, 0),
                make_input_event(EV_SYN, SYN_REPORT, 0),
            ];
            write_uinput_events(self.fd.as_raw_fd(), &events)
        }
    }

    impl Drop for UinputWakeDevice {
        fn drop(&mut self) {
            if self.created {
                unsafe {
                    let _ = libc::ioctl(self.fd.as_raw_fd(), UI_DEV_DESTROY as _);
                }
            }
        }
    }

    pub struct EvdevGrabHandle {
        async_fd: AsyncFd<OwnedFd>,
        device_path: PathBuf,
        uinput: Option<UinputWakeDevice>,
    }

    impl EvdevGrabHandle {
        /// Opens `device_path`, verifies neither `KEY_POWER` nor `KEY_VOLUMEDOWN` is currently
        /// held via `EVIOCGKEY`, and acquires `EVIOCGRAB`.
        pub fn try_acquire(device_path: &Path) -> GrabAttempt {
            let file = match OpenOptions::new()
                .read(true)
                .custom_flags(libc::O_NONBLOCK)
                .open(device_path)
            {
                Ok(f) => f,
                Err(err) => {
                    return GrabAttempt::Unavailable(format!(
                        "open {} failed: {err}",
                        device_path.display()
                    ));
                }
            };

            let fd = file.as_raw_fd();
            if any_physical_key_held(fd) {
                return GrabAttempt::KeysHeld;
            }

            let grab_rc = unsafe { libc::ioctl(fd, EVIOCGRAB as _, 1 as libc::c_int) };
            if grab_rc < 0 {
                let err = io::Error::last_os_error();
                return GrabAttempt::Unavailable(format!(
                    "EVIOCGRAB on {} failed: {err}",
                    device_path.display()
                ));
            }

            let owned: OwnedFd = file.into();
            // SAFETY: `OwnedFd` owns the open non-blocking evdev descriptor for the lifetime of `AsyncFd`.
            match unsafe { AsyncFd::register(owned) } {
                Ok(async_fd) => GrabAttempt::Acquired(Self {
                    async_fd,
                    device_path: device_path.to_path_buf(),
                    uinput: UinputWakeDevice::try_create(),
                }),
                Err(err) => GrabAttempt::Unavailable(format!("AsyncFd failed: {err}")),
            }
        }

        #[cfg(test)]
        pub(super) fn from_test_uinput_fd(event_fd: OwnedFd, uinput_fd: OwnedFd) -> Self {
            // SAFETY: test supplies a non-blocking `OwnedFd` valid for the lifetime of `AsyncFd`.
            let async_fd = unsafe { AsyncFd::register(event_fd) }.unwrap();
            Self {
                async_fd,
                device_path: PathBuf::from("/dev/input/test"),
                uinput: Some(UinputWakeDevice::from_test_fd(uinput_fd)),
            }
        }

        pub fn has_uinput(&self) -> bool {
            self.uinput.is_some()
        }

        pub fn emit_wakeup(&self) -> bool {
            self.uinput
                .as_ref()
                .is_some_and(UinputWakeDevice::emit_wakeup)
        }

        pub fn device_path(&self) -> &Path {
            &self.device_path
        }

        /// Reads the next Power/Side press or release event asynchronously.
        /// Ignores kernel key-repeat (`value == 2`) and non-target events.
        pub async fn next_key_event(&self) -> io::Result<(PhysicalKey, bool)> {
            loop {
                let mut guard = self.async_fd.readable().await?;
                match guard.try_io(|inner| read_one_input_event(inner.get_ref().as_raw_fd())) {
                    Ok(Ok(ev)) => {
                        if ev.type_ == EV_KEY && (ev.value == 0 || ev.value == 1) {
                            let pressed = ev.value == 1;
                            if ev.code == KEY_POWER {
                                return Ok((PhysicalKey::Power, pressed));
                            }
                            if ev.code == KEY_VOLUMEDOWN {
                                return Ok((PhysicalKey::Side, pressed));
                            }
                        }
                    }
                    Ok(Err(err)) => return Err(err),
                    Err(_would_block) => continue,
                }
            }
        }

        pub fn release(self) {
            drop(self);
        }
    }

    impl Drop for EvdevGrabHandle {
        fn drop(&mut self) {
            let fd = self.async_fd.get_ref().as_raw_fd();
            let _ = unsafe { libc::ioctl(fd, EVIOCGRAB as _, 0 as libc::c_int) };
        }
    }

    pub fn probe_hardware() -> HardwareProbe {
        let uinput_available = Path::new("/dev/uinput").exists();
        let input_device = discover_input_device();
        HardwareProbe {
            evdev_available: input_device.is_some(),
            uinput_available,
            input_device,
        }
    }

    fn discover_input_device() -> Option<PathBuf> {
        if let Ok(override_path) = std::env::var("LINKLAN_INPUT_DEVICE") {
            let trimmed = override_path.trim();
            if !trimmed.is_empty() {
                let p = PathBuf::from(trimmed);
                if p.exists() {
                    return Some(p);
                }
            }
        }

        if let Ok(entries) = fs::read_dir("/dev/input") {
            let mut candidates: Vec<PathBuf> = entries
                .flatten()
                .map(|e| e.path())
                .filter(|p| {
                    p.file_name()
                        .and_then(|n| n.to_str())
                        .is_some_and(|n| n.starts_with("event"))
                })
                .collect();
            candidates.sort();
            for path in candidates {
                if let Some(name) = read_evdev_name(&path) {
                    if name.eq_ignore_ascii_case("mtk-kpd") || name.contains("mtk-kpd") {
                        return Some(path);
                    }
                }
            }
        }

        let fallback = PathBuf::from("/dev/input/event1");
        if fallback.exists() {
            Some(fallback)
        } else {
            None
        }
    }

    fn read_evdev_name(path: &Path) -> Option<String> {
        let file = File::open(path).ok()?;
        let mut buf = [0u8; 128];
        let rc = unsafe { libc::ioctl(file.as_raw_fd(), EVIOCGNAME_128 as _, buf.as_mut_ptr()) };
        if rc < 0 {
            return None;
        }
        let nul = buf.iter().position(|&b| b == 0).unwrap_or(buf.len());
        Some(String::from_utf8_lossy(&buf[..nul]).trim().to_string())
    }

    fn any_physical_key_held(fd: libc::c_int) -> bool {
        let mut bits = [0u8; KEY_BITS_LEN];
        let rc = unsafe { libc::ioctl(fd, EVIOCGKEY_LEN as _, bits.as_mut_ptr()) };
        if rc < 0 {
            return false;
        }
        is_key_bit_set(&bits, KEY_POWER) || is_key_bit_set(&bits, KEY_VOLUMEDOWN)
    }

    pub(crate) fn is_key_bit_set(bits: &[u8], code: u16) -> bool {
        let idx = usize::from(code) / 8;
        let bit = usize::from(code) % 8;
        bits.get(idx).is_some_and(|byte| (byte & (1u8 << bit)) != 0)
    }

    fn read_one_input_event(fd: libc::c_int) -> io::Result<libc::input_event> {
        let mut ev: libc::input_event = unsafe { std::mem::zeroed() };
        let size = std::mem::size_of::<libc::input_event>();
        let rc = unsafe { libc::read(fd, (&mut ev as *mut libc::input_event).cast(), size) };
        if rc < 0 {
            return Err(io::Error::last_os_error());
        }
        if (rc as usize) < size {
            return Err(io::Error::new(
                io::ErrorKind::UnexpectedEof,
                "short evdev read",
            ));
        }
        Ok(ev)
    }

    fn make_input_event(kind: u16, code: u16, value: i32) -> libc::input_event {
        let mut ev: libc::input_event = unsafe { std::mem::zeroed() };
        ev.type_ = kind;
        ev.code = code;
        ev.value = value;
        ev
    }

    fn write_uinput_events(fd: libc::c_int, events: &[libc::input_event]) -> bool {
        let size = std::mem::size_of_val(events);
        loop {
            let rc = unsafe { libc::write(fd, events.as_ptr().cast(), size) };
            if rc == size as isize {
                return true;
            }
            if rc < 0 && io::Error::last_os_error().kind() == io::ErrorKind::Interrupted {
                continue;
            }
            return false;
        }
    }
}

#[cfg(not(target_os = "linux"))]
mod stub {
    use std::io;
    use std::path::{Path, PathBuf};

    use super::{HardwareProbe, PhysicalKey};

    pub enum GrabAttempt {
        Acquired(EvdevGrabHandle),
        KeysHeld,
        Unavailable(String),
    }

    pub struct EvdevGrabHandle {
        device_path: PathBuf,
    }

    impl EvdevGrabHandle {
        pub fn try_acquire(_device_path: &Path) -> GrabAttempt {
            GrabAttempt::Unavailable("evdev is only supported on Linux".to_string())
        }

        pub fn device_path(&self) -> &Path {
            &self.device_path
        }

        pub fn has_uinput(&self) -> bool {
            false
        }

        pub fn emit_wakeup(&self) -> bool {
            false
        }

        pub async fn next_key_event(&self) -> io::Result<(PhysicalKey, bool)> {
            std::future::pending().await
        }

        pub fn release(self) {}
    }

    pub fn probe_hardware() -> HardwareProbe {
        HardwareProbe::default()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn display_awake_reads_sysfs_backlight_brightness() {
        let tmp = tempfile::tempdir().unwrap();
        assert!(is_display_awake(tmp.path()));

        let bl = tmp.path().join("class/leds/lcd-backlight/brightness");
        std::fs::create_dir_all(bl.parent().unwrap()).unwrap();
        std::fs::write(&bl, "0\n").unwrap();
        assert!(!is_display_awake(tmp.path()));

        std::fs::write(&bl, "128\n").unwrap();
        assert!(is_display_awake(tmp.path()));
    }

    #[cfg(target_os = "linux")]
    #[test]
    fn key_bitmask_helper_detects_power_and_side_keys() {
        let mut bits = [0u8; 96];
        assert!(!linux::is_key_bit_set(&bits, KEY_POWER));
        assert!(!linux::is_key_bit_set(&bits, KEY_VOLUMEDOWN));
        bits[usize::from(KEY_POWER) / 8] |= 1 << (usize::from(KEY_POWER) % 8);
        assert!(linux::is_key_bit_set(&bits, KEY_POWER));
        assert!(!linux::is_key_bit_set(&bits, KEY_VOLUMEDOWN));
        bits[usize::from(KEY_VOLUMEDOWN) / 8] |= 1 << (usize::from(KEY_VOLUMEDOWN) % 8);
        assert!(linux::is_key_bit_set(&bits, KEY_VOLUMEDOWN));
    }

    #[cfg(target_os = "linux")]
    fn make_nonblocking_pipe() -> (std::os::fd::OwnedFd, std::os::fd::OwnedFd) {
        use std::os::fd::FromRawFd;
        let mut fds = [0 as libc::c_int; 2];
        assert_eq!(
            unsafe { libc::pipe2(fds.as_mut_ptr(), libc::O_NONBLOCK | libc::O_CLOEXEC) },
            0
        );
        unsafe {
            (
                std::os::fd::OwnedFd::from_raw_fd(fds[0]),
                std::os::fd::OwnedFd::from_raw_fd(fds[1]),
            )
        }
    }

    #[cfg(target_os = "linux")]
    fn read_four_events(fd: &std::os::fd::OwnedFd) -> Vec<(u16, u16, i32)> {
        use std::os::fd::AsRawFd;
        let ev_size = std::mem::size_of::<libc::input_event>();
        let mut buf = vec![0u8; ev_size * 4];
        let rc = unsafe { libc::read(fd.as_raw_fd(), buf.as_mut_ptr().cast(), buf.len()) };
        assert_eq!(rc, buf.len() as isize);
        (0..4)
            .map(|i| {
                let ev: libc::input_event =
                    unsafe { std::ptr::read_unaligned(buf[i * ev_size..].as_ptr().cast()) };
                (ev.type_, ev.code, ev.value)
            })
            .collect()
    }

    #[cfg(unix)]
    fn make_input_shim_runner(dir: &Path) -> (BinRunner, PathBuf) {
        let bin = dir.join("bin");
        let log_path = dir.join("input-calls.log");
        let script = format!(
            "#!/bin/sh\nprintf '%s\\n' \"$*\" >> '{}'\n",
            log_path.display()
        );
        crate::test_support::write_sh_stubs(&bin, &[("input", &script)]);
        (BinRunner::new(bin), log_path)
    }

    #[cfg(target_os = "linux")]
    #[test]
    fn uinput_wake_device_writes_wakeup_pulse_and_stays_open() {
        let (read_fd, write_fd) = make_nonblocking_pipe();
        let dev = linux::UinputWakeDevice::from_test_fd(write_fd);
        let expected = vec![
            (linux::EV_KEY, KEY_WAKEUP, 1),
            (linux::EV_SYN, linux::SYN_REPORT, 0),
            (linux::EV_KEY, KEY_WAKEUP, 0),
            (linux::EV_SYN, linux::SYN_REPORT, 0),
        ];

        assert!(dev.emit_wakeup());
        assert_eq!(read_four_events(&read_fd), expected);

        assert!(dev.emit_wakeup());
        assert_eq!(read_four_events(&read_fd), expected);

        drop(read_fd);
        assert!(!dev.emit_wakeup());
    }

    #[cfg(target_os = "linux")]
    #[tokio::test]
    async fn trigger_wake_display_skips_input_fallback_when_uinput_succeeds() {
        let tmp = tempfile::tempdir().unwrap();
        let (runner, log_path) = make_input_shim_runner(tmp.path());
        let (ev_read, _ev_write) = make_nonblocking_pipe();
        let (u_read, u_write) = make_nonblocking_pipe();
        let grab = EvdevGrabHandle::from_test_uinput_fd(ev_read, u_write);
        assert!(grab.has_uinput());

        trigger_wake_display(Some(&grab), &runner, &LogRing::new()).await;

        assert!(!log_path.exists());
        assert_eq!(
            read_four_events(&u_read),
            vec![
                (linux::EV_KEY, KEY_WAKEUP, 1),
                (linux::EV_SYN, linux::SYN_REPORT, 0),
                (linux::EV_KEY, KEY_WAKEUP, 0),
                (linux::EV_SYN, linux::SYN_REPORT, 0),
            ]
        );
    }

    #[cfg(target_os = "linux")]
    #[tokio::test]
    async fn trigger_wake_display_falls_back_when_uinput_write_fails() {
        let tmp = tempfile::tempdir().unwrap();
        let (runner, log_path) = make_input_shim_runner(tmp.path());
        let (ev_read, _ev_write) = make_nonblocking_pipe();
        let (u_read, u_write) = make_nonblocking_pipe();
        drop(u_read);
        let grab = EvdevGrabHandle::from_test_uinput_fd(ev_read, u_write);

        trigger_wake_display(Some(&grab), &runner, &LogRing::new()).await;

        let calls = std::fs::read_to_string(&log_path).unwrap();
        assert_eq!(calls, "keyevent 224\n");
    }

    #[cfg(unix)]
    #[tokio::test]
    async fn trigger_wake_display_falls_back_when_grab_is_none() {
        let tmp = tempfile::tempdir().unwrap();
        let (runner, log_path) = make_input_shim_runner(tmp.path());

        trigger_wake_display(None, &runner, &LogRing::new()).await;

        let calls = std::fs::read_to_string(&log_path).unwrap();
        assert_eq!(calls, "keyevent 224\n");
    }
}
