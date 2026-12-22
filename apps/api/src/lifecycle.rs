use std::future::Future;
use std::pin::Pin;
use std::sync::{Arc, Mutex};
use std::time::Duration;

use tokio::sync::watch;

pub type BoxFuture<'a, T> = Pin<Box<dyn Future<Output = T> + Send + 'a>>;

pub const DEFAULT_SUBSYSTEM_SHUTDOWN_TIMEOUT: Duration = Duration::from_secs(5);

#[derive(Clone, Debug)]
pub struct ShutdownController {
    tx: watch::Sender<bool>,
}

impl Default for ShutdownController {
    fn default() -> Self {
        Self::new()
    }
}

impl ShutdownController {
    pub fn new() -> Self {
        let (tx, _rx) = watch::channel(false);
        Self { tx }
    }

    pub fn signal(&self) -> ShutdownSignal {
        ShutdownSignal {
            rx: self.tx.subscribe(),
        }
    }

    pub fn trigger(&self) {
        let _ = self.tx.send(true);
    }

    pub fn is_triggered(&self) -> bool {
        *self.tx.borrow()
    }
}

#[derive(Clone, Debug)]
pub struct ShutdownSignal {
    rx: watch::Receiver<bool>,
}

impl ShutdownSignal {
    pub fn is_triggered(&self) -> bool {
        *self.rx.borrow()
    }

    pub async fn wait(&mut self) {
        while !*self.rx.borrow_and_update() {
            if self.rx.changed().await.is_err() {
                return;
            }
        }
    }
}

pub trait Subsystem: Send + Sync {
    fn name(&self) -> &'static str;
    fn shutdown(&self) -> BoxFuture<'_, ()>;
    fn health_snapshot(&self) -> serde_json::Value;
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ShutdownReport {
    pub stopped: Vec<&'static str>,
    pub timed_out: Vec<&'static str>,
}

pub struct SubsystemRegistry {
    subsystems: Mutex<Vec<Arc<dyn Subsystem>>>,
    shutdown_timeout: Duration,
}

impl Default for SubsystemRegistry {
    fn default() -> Self {
        Self::with_default_timeout()
    }
}

impl SubsystemRegistry {
    pub fn new(shutdown_timeout: Duration) -> Self {
        Self {
            subsystems: Mutex::new(Vec::new()),
            shutdown_timeout,
        }
    }

    pub fn with_default_timeout() -> Self {
        Self::new(DEFAULT_SUBSYSTEM_SHUTDOWN_TIMEOUT)
    }

    pub fn register(&self, subsystem: Arc<dyn Subsystem>) {
        self.subsystems
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .push(subsystem);
    }

    pub fn len(&self) -> usize {
        self.subsystems
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .len()
    }

    pub fn is_empty(&self) -> bool {
        self.len() == 0
    }

    pub fn health_snapshots(&self) -> serde_json::Value {
        let snapshot: Vec<Arc<dyn Subsystem>> = self
            .subsystems
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .clone();
        let mut map = serde_json::Map::with_capacity(snapshot.len());
        for sub in snapshot {
            map.insert(sub.name().to_string(), sub.health_snapshot());
        }
        serde_json::Value::Object(map)
    }

    pub async fn shutdown_all(&self) -> ShutdownReport {
        let snapshot: Vec<Arc<dyn Subsystem>> = self
            .subsystems
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .clone();
        let mut stopped = Vec::with_capacity(snapshot.len());
        let mut timed_out = Vec::new();
        for sub in snapshot.into_iter().rev() {
            let name = sub.name();
            match tokio::time::timeout(self.shutdown_timeout, sub.shutdown()).await {
                Ok(()) => stopped.push(name),
                Err(_) => timed_out.push(name),
            }
        }
        ShutdownReport { stopped, timed_out }
    }
}

#[cfg(test)]
mod tests {
    use std::sync::atomic::{AtomicBool, Ordering};

    use serde_json::json;

    use super::*;

    struct TestSubsystem {
        name: &'static str,
        order: Arc<Mutex<Vec<&'static str>>>,
        delay: Duration,
        stopped: AtomicBool,
    }

    impl TestSubsystem {
        fn new(name: &'static str, order: Arc<Mutex<Vec<&'static str>>>, delay: Duration) -> Self {
            Self {
                name,
                order,
                delay,
                stopped: AtomicBool::new(false),
            }
        }
    }

    impl Subsystem for TestSubsystem {
        fn name(&self) -> &'static str {
            self.name
        }

        fn shutdown(&self) -> BoxFuture<'_, ()> {
            Box::pin(async move {
                if !self.delay.is_zero() {
                    tokio::time::sleep(self.delay).await;
                }
                self.stopped.store(true, Ordering::Relaxed);
                self.order.lock().unwrap().push(self.name);
            })
        }

        fn health_snapshot(&self) -> serde_json::Value {
            json!({
                "ok": !self.stopped.load(Ordering::Relaxed),
                "stopped": self.stopped.load(Ordering::Relaxed),
            })
        }
    }

    #[tokio::test]
    async fn shutdown_signal_wakes_all_waiters_and_handles_pre_triggered() {
        let ctrl = ShutdownController::new();
        assert!(!ctrl.is_triggered());
        let mut sig_a = ctrl.signal();
        let mut sig_b = ctrl.signal();

        let task_a = tokio::spawn(async move { sig_a.wait().await });
        let task_b = tokio::spawn(async move { sig_b.wait().await });
        tokio::task::yield_now().await;

        ctrl.trigger();
        ctrl.trigger();
        assert!(ctrl.is_triggered());

        tokio::time::timeout(Duration::from_secs(1), task_a)
            .await
            .unwrap()
            .unwrap();
        tokio::time::timeout(Duration::from_secs(1), task_b)
            .await
            .unwrap()
            .unwrap();

        let mut late = ctrl.signal();
        assert!(late.is_triggered());
        tokio::time::timeout(Duration::from_millis(100), late.wait())
            .await
            .unwrap();
    }

    #[tokio::test]
    async fn shutdown_signal_exits_when_controller_dropped() {
        let ctrl = ShutdownController::new();
        let mut sig = ctrl.signal();
        drop(ctrl);
        tokio::time::timeout(Duration::from_millis(100), sig.wait())
            .await
            .unwrap();
    }

    #[tokio::test]
    async fn registry_shuts_down_in_reverse_order_and_isolates_timeouts() {
        let order = Arc::new(Mutex::new(Vec::new()));
        let reg = SubsystemRegistry::new(Duration::from_millis(40));
        reg.register(Arc::new(TestSubsystem::new(
            "first",
            Arc::clone(&order),
            Duration::ZERO,
        )));
        reg.register(Arc::new(TestSubsystem::new(
            "slow",
            Arc::clone(&order),
            Duration::from_millis(250),
        )));
        reg.register(Arc::new(TestSubsystem::new(
            "last",
            Arc::clone(&order),
            Duration::ZERO,
        )));

        assert_eq!(reg.len(), 3);
        assert!(!reg.is_empty());

        let before = reg.health_snapshots();
        assert_eq!(before["first"]["ok"], true);
        assert_eq!(before["slow"]["ok"], true);
        assert_eq!(before["last"]["ok"], true);

        let report = reg.shutdown_all().await;
        assert_eq!(report.stopped, vec!["last", "first"]);
        assert_eq!(report.timed_out, vec!["slow"]);
        assert_eq!(*order.lock().unwrap(), vec!["last", "first"]);

        let after = reg.health_snapshots();
        assert_eq!(after["first"]["stopped"], true);
        assert_eq!(after["slow"]["stopped"], false);
        assert_eq!(after["last"]["stopped"], true);
    }
}
