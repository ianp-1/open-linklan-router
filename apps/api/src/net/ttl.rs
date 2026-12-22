use std::path::PathBuf;
use std::sync::Arc;

use tokio::sync::{Mutex, RwLock};

use crate::config::AgentConfig;
use crate::error::{AppError, AppResult};
use crate::net::firewall::{ensure_chain_jump_for, ensure_rule, flush_chain_if_exists};
use crate::net::util::save_agent_config;
use crate::net_plane::{RoutingCoordinator, WAN_CANDIDATES};
use crate::redact::LogRing;
use crate::shim_exec::BinRunner;
use crate::types::TtlConfig;

pub const CHAIN_TTL: &str = "LINKLAN_TTL";
const TTL_OFFLOAD_OWNER: &str = "ttl";

#[derive(Clone)]
pub struct TtlManager {
    runner: BinRunner,
    config: Arc<RwLock<AgentConfig>>,
    config_path: PathBuf,
    routing: RoutingCoordinator,
    logs: LogRing,
    apply_lock: Arc<Mutex<()>>,
}

impl TtlManager {
    pub fn new(
        runner: BinRunner,
        config: Arc<RwLock<AgentConfig>>,
        data_dir: PathBuf,
        routing: RoutingCoordinator,
        logs: LogRing,
    ) -> Self {
        Self {
            runner,
            config,
            config_path: data_dir.join("config.toml"),
            routing,
            logs,
            apply_lock: Arc::new(Mutex::new(())),
        }
    }

    pub async fn get_config(&self) -> TtlConfig {
        self.config.read().await.ttl.clone()
    }

    pub async fn apply_if_enabled(&self) {
        let cfg = self.get_config().await;
        if cfg.enabled {
            if let Err(e) = self.apply_inner(&cfg).await {
                self.logs.push(
                    "WARN",
                    "net::ttl",
                    &format!("ttl startup apply failed: {e}"),
                );
            }
        }
    }

    pub async fn update(&self, req: TtlConfig) -> AppResult<TtlConfig> {
        validate_ttl_config(&req)?;
        let _g = self.apply_lock.lock().await;
        if req.enabled {
            self.apply_inner(&req).await?;
        } else {
            self.teardown_inner().await;
        }
        let next_ttl = req.clone();
        save_agent_config(&self.config, &self.config_path, move |c| c.ttl = next_ttl).await?;
        self.logs.push(
            "INFO",
            "net::ttl",
            &format!(
                "ttl/hl updated enabled={} v4={} v6={}",
                req.enabled, req.ipv4_ttl, req.ipv6_hl
            ),
        );
        Ok(req)
    }

    async fn apply_inner(&self, cfg: &TtlConfig) -> AppResult<()> {
        let _ = self.routing.acquire_offload_bypass(TTL_OFFLOAD_OWNER).await;
        let eth_is_lan = self
            .routing
            .lan_interfaces()
            .await
            .iter()
            .any(|i| i == "eth0");
        let (v4_str, v6_str) = (cfg.ipv4_ttl.to_string(), cfg.ipv6_hl.to_string());
        for tool in ["iptables", "ip6tables"] {
            ensure_chain_jump_for(&self.runner, tool, Some("mangle"), "POSTROUTING", CHAIN_TTL)
                .await?;
            flush_chain_if_exists(&self.runner, tool, Some("mangle"), CHAIN_TTL).await;
        }
        for &wan in WAN_CANDIDATES
            .iter()
            .filter(|w| !(eth_is_lan && **w == "eth0"))
        {
            for (tool, target, flag, val) in [
                ("iptables", "TTL", "--ttl-set", v4_str.as_str()),
                ("ip6tables", "HL", "--hl-set", v6_str.as_str()),
            ] {
                ensure_rule(
                    &self.runner,
                    tool,
                    Some("mangle"),
                    &[CHAIN_TTL, "-o", wan, "-j", target, flag, val],
                    false,
                )
                .await?;
            }
        }
        Ok(())
    }

    async fn teardown_inner(&self) {
        for tool in ["iptables", "ip6tables"] {
            flush_chain_if_exists(&self.runner, tool, Some("mangle"), CHAIN_TTL).await;
        }
        let _ = self.routing.release_offload_bypass(TTL_OFFLOAD_OWNER).await;
    }
}

pub fn validate_ttl_config(cfg: &TtlConfig) -> AppResult<()> {
    if cfg.ipv4_ttl == 0 {
        return Err(AppError::bad_request("ipv4_ttl must be in 1..=255"));
    }
    if cfg.ipv6_hl == 0 {
        return Err(AppError::bad_request("ipv6_hl must be in 1..=255"));
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[cfg(unix)]
    #[tokio::test]
    async fn ttl_manager_sets_ipv4_ttl_and_ipv6_hl_in_dedicated_mangle_chain_and_cleans_up() {
        let dir = tempfile::tempdir().unwrap();
        let bin = dir.path().join("bin");
        let log = dir.path().join("xt.log");
        let xt = format!(
            "#!/bin/sh\necho \"$0 $*\" >> \"{}\"\nfor a in \"$@\"; do [ \"$a\" = \"-C\" ] && exit 1; done\nexit 0\n",
            log.display()
        );
        crate::test_support::write_sh_stubs(
            &bin,
            &[
                ("iptables", &xt),
                ("ip6tables", &xt),
                ("settings", "#!/bin/sh\necho 0\n"),
                ("tc", "#!/bin/sh\nexit 0\n"),
            ],
        );

        let runner = BinRunner::new(&bin);
        let routing = RoutingCoordinator::new(runner.clone(), dir.path().to_path_buf());
        let mgr = TtlManager::new(
            runner,
            Arc::new(RwLock::new(AgentConfig::default())),
            dir.path().to_path_buf(),
            routing,
            LogRing::new(),
        );

        assert!(mgr
            .update(TtlConfig {
                enabled: true,
                ipv4_ttl: 0,
                ipv6_hl: 65
            })
            .await
            .is_err());
        mgr.update(TtlConfig {
            enabled: true,
            ipv4_ttl: 65,
            ipv6_hl: 65,
        })
        .await
        .unwrap();

        let calls = std::fs::read_to_string(&log).unwrap();
        assert!(
            calls.contains("iptables -w 5 -t mangle -A LINKLAN_TTL -o ccmni0 -j TTL --ttl-set 65")
        );
        assert!(
            calls.contains("ip6tables -w 5 -t mangle -A LINKLAN_TTL -o ccmni0 -j HL --hl-set 65")
        );

        std::fs::write(&log, "").unwrap();
        mgr.update(TtlConfig {
            enabled: false,
            ipv4_ttl: 65,
            ipv6_hl: 65,
        })
        .await
        .unwrap();
        let td = std::fs::read_to_string(&log).unwrap();
        assert!(td.contains("iptables -w 5 -t mangle -F LINKLAN_TTL"));
        assert!(td.contains("ip6tables -w 5 -t mangle -F LINKLAN_TTL"));
    }
}
