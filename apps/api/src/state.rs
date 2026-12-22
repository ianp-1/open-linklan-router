use std::sync::Arc;

use crate::config::{AgentConfig, CliArgs};
use crate::config_store::ConfigStore;
use crate::esim::EsimService;
use crate::events::EventHub;
use crate::lifecycle::{ShutdownController, SubsystemRegistry};
use crate::modem::ModemService;
use crate::net::NetManager;
use crate::otel::OtelExporter;
use crate::plugins::PluginRegistry;
use crate::redact::LogRing;
use crate::services::ServicesManager;
use crate::shim_exec::BinRunner;
use crate::sysfs::SysfsAdapter;
use crate::telemetry_history::TelemetryHistoryStore;
use crate::updater::OtaUpdater;

#[derive(Clone)]
pub struct AppState {
    pub args: CliArgs,
    pub config: Arc<tokio::sync::RwLock<AgentConfig>>,
    pub config_store: ConfigStore,
    pub runner: BinRunner,
    pub events: Arc<EventHub>,
    pub rf_history: Arc<TelemetryHistoryStore>,
    pub logs: LogRing,
    pub otel: OtelExporter,
    pub modem: Arc<ModemService>,
    pub esim: Arc<EsimService>,
    pub sysfs: Arc<SysfsAdapter>,
    pub net: Arc<NetManager>,
    pub services: Arc<ServicesManager>,
    pub plugins: Arc<PluginRegistry>,
    pub updater: Arc<OtaUpdater>,
    pub shutdown: ShutdownController,
    pub subsystems: Arc<SubsystemRegistry>,
    pub auth_tokens: Arc<AuthTokens>,
}

#[derive(Debug, Clone)]
pub struct AuthTokens {
    pub lcd_token: String,
    pub stub_token: String,
}
