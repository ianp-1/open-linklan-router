---- MODULE WanFailover ----

\* Models the WanManager actor and pure policy reducer for open-linklan
\* multi-WAN failover (cellular ccmni0, USB-C Ethernet eth0, Wi-Fi STA wlan0),
\* grounded in LA7-5G HIL-1 empirical findings (docs/modem-and-network.md #4):
\*   - set-wifi-enabled disabled keeps ap0/hostapd untouched (on-demand sleep;
\*     disabling clears scan cache so wake precedes scan/connect).
\*   - Android Tethering/netd auto-switches pref 18000/22000 + NAT/FORWARD when
\*     active default network changes (score 40 demote / 60 explicit promote;
\*     reset-connected-score leaves cached score=40).
\*   - Tailscale netlink watchdog moves pref 5240 to the active WAN table.
\*   - ccmni0 (HttpProxy + 2 DNS) vs wlan0 (0 proxy + 1 DNS) requires resetting
\*     pooled SM-DP+ HTTP client and DNS cache on every WAN switch.
\*   - eth0 role is mutually exclusive between WAN upstream and LAN tether
\*     (TETHERING_ETHERNET = 5).
\*
\* Runtime defaults map to bounded model constants:
\*   FailThreshold=3 -> 2, RecoverThreshold=2 -> 2,
\*   Cooldown=30s -> MaxCooldown=2, AssistTtl -> MaxAssistTtl=2.
\* Safety properties only (matches AgentLifecycle, AgentUpdater, EsimDownload).

EXTENDS Naturals, Sequences, FiniteSets

CONSTANTS
    FailThreshold,
    RecoverThreshold,
    MaxCooldown,
    MaxAssistTtl,
    AllowNoDataCellularWinBug,
    AllowCaptiveBlackholeBug,
    AllowEthDualRoleBug,
    AllowIdleWifiWasteBug,
    AllowTailscaleDriftBug,
    AllowOscillationBug,
    AllowKillSwitchLeakBug,
    CheckTailscale,
    CheckDoh,
    CheckKillSwitch

ASSUME FailThreshold \in Nat /\ FailThreshold >= 1
ASSUME RecoverThreshold \in Nat /\ RecoverThreshold >= 1
ASSUME MaxCooldown \in Nat /\ MaxCooldown >= 1
ASSUME MaxAssistTtl \in Nat /\ MaxAssistTtl >= 1
ASSUME AllowNoDataCellularWinBug \in BOOLEAN
ASSUME AllowCaptiveBlackholeBug \in BOOLEAN
ASSUME AllowEthDualRoleBug \in BOOLEAN
ASSUME AllowIdleWifiWasteBug \in BOOLEAN
ASSUME AllowTailscaleDriftBug \in BOOLEAN
ASSUME AllowOscillationBug \in BOOLEAN
ASSUME AllowKillSwitchLeakBug \in BOOLEAN
ASSUME CheckTailscale \in BOOLEAN
ASSUME CheckDoh \in BOOLEAN
ASSUME CheckKillSwitch \in BOOLEAN

VARIABLES
    mode,
    priority,
    eth_role,
    eth_plugged,
    wifi_saved,
    wlan0_enabled,
    link_up,
    inet_ok,
    captive,
    health,
    fail_streak,
    ok_streak,
    cooldown,
    active_wan,
    route_table,
    tailscale_enabled,
    ts_rule_table,
    ts_sync_pending,
    smdp_dns_stale,
    doh_configured,
    doh_redirect_active,
    assist_ttl,
    flapped,
    manual_scan,
    kill_switch_enabled,
    vpn_up,
    lan_wan_direct_blocked

vars == <<
    mode, priority, eth_role, eth_plugged, wifi_saved, wlan0_enabled,
    link_up, inet_ok, captive, health, fail_streak, ok_streak,
    cooldown, active_wan, route_table,
    tailscale_enabled, ts_rule_table, ts_sync_pending, smdp_dns_stale,
    doh_configured, doh_redirect_active, assist_ttl,
    flapped, manual_scan,
    kill_switch_enabled, vpn_up, lan_wan_direct_blocked
>>

Wans == {"cellular", "ethernet", "wifi"}
Modes == {"auto", "cellular_only", "wifi_only", "ethernet_only"}
EthRoles == {"wan", "lan_tether"}
HealthStates == {"down", "no_data", "captive", "healthy"}
RouteTables == {"ccmni0", "eth0", "wlan0", "none"}

PriorityPerms == {
    <<"cellular", "ethernet", "wifi">>,
    <<"ethernet", "wifi", "cellular">>
}

TableFor(w) ==
    CASE w = "cellular" -> "ccmni0"
      [] w = "ethernet" -> "eth0"
      [] w = "wifi"     -> "wlan0"
      [] OTHER          -> "none"

Rank(prio, w) ==
    IF prio[1] = w THEN 1
    ELSE IF prio[2] = w THEN 2
    ELSE 3

HigherPriority(prio, w1, w2) ==
    Rank(prio, w1) < Rank(prio, w2)

IsAllowedByMode(w, m, erole) ==
    /\ (m = "auto"
        \/ (m = "cellular_only" /\ w = "cellular")
        \/ (m = "wifi_only" /\ w = "wifi")
        \/ (m = "ethernet_only" /\ w = "ethernet"))
    /\ (w = "ethernet" => erole = "wan")

IsLinkUsable(w, m, erole, lu) ==
    /\ IsAllowedByMode(w, m, erole)
    /\ lu[w]

IsHealthyUsable(w, m, erole, lu, cap, hl) ==
    /\ IsLinkUsable(w, m, erole, lu)
    /\ ~cap[w]
    /\ hl[w] = "healthy"

IsCaptiveUsable(w, m, erole, lu, cap, hl) ==
    /\ IsLinkUsable(w, m, erole, lu)
    /\ (cap[w] \/ hl[w] = "captive")

IsNoDataUsable(w, m, erole, lu, cap, hl) ==
    /\ IsLinkUsable(w, m, erole, lu)
    /\ ~cap[w]
    /\ hl[w] /= "healthy"
    /\ hl[w] /= "captive"

BestInSet(prio, S) ==
    IF prio[1] \in S THEN prio[1]
    ELSE IF prio[2] \in S THEN prio[2]
    ELSE prio[3]

PickWan(prio, m, erole, lu, cap, hl) ==
    LET healthy == {w \in Wans :
            IsHealthyUsable(w, m, erole, lu, cap, hl)
            \/ (AllowNoDataCellularWinBug /\ w = "cellular" /\ IsLinkUsable(w, m, erole, lu))}
        captiveS == {w \in Wans : IsCaptiveUsable(w, m, erole, lu, cap, hl)}
        noData == {w \in Wans : IsNoDataUsable(w, m, erole, lu, cap, hl)}
    IN IF healthy /= {} THEN BestInSet(prio, healthy)
       ELSE IF captiveS /= {} THEN BestInSet(prio, captiveS)
       ELSE IF noData /= {} THEN BestInSet(prio, noData)
       ELSE "none"

HigherHealthyThanWifi(prio, m, erole, lu, cap, hl) ==
    \E w \in Wans :
        /\ w /= "wifi"
        /\ HigherPriority(prio, w, "wifi")
        /\ IsHealthyUsable(w, m, erole, lu, cap, hl)

WifiNeeded(prio, m, ws, ms, active, erole, lu, cap, hl) ==
    \/ ms
    \/ m = "wifi_only"
    \/ /\ m = "auto"
       /\ ws
       /\ (active = "wifi" \/ ~HigherHealthyThanWifi(prio, m, erole, lu, cap, hl))

IsActiveCaptive(w, cap, hl) ==
    w /= "none" /\ (cap[w] \/ hl[w] = "captive")

NeedsEmergencySwitch(cur, m, erole, lu, cap, hl) ==
    \/ cur = "none"
    \/ ~IsLinkUsable(cur, m, erole, lu)
    \/ /\ IsActiveCaptive(cur, cap, hl)
       /\ \E w \in Wans : IsHealthyUsable(w, m, erole, lu, cap, hl)
    \/ /\ hl[cur] /= "healthy"
       /\ ~cap[cur]
       /\ hl[cur] /= "captive"
       /\ \E w \in Wans :
            IsHealthyUsable(w, m, erole, lu, cap, hl)
            \/ IsCaptiveUsable(w, m, erole, lu, cap, hl)

\* Pure policy transition matching WanManager::reduce(state, event).
\* Computes active_wan, route_table, wlan0 sleep/wake, Tailscale rule sync,
\* SM-DP+ DNS/proxy invalidation, DoH captive bypass, cooldown, and flap state.
Reconcile(m, erole, ep, ws, ms, lu, iok, cap, hl, fs, os, cd, ts_en, doh_cfg, attl) ==
    LET target == PickWan(priority, m, erole, lu, cap, hl)
        emerg == NeedsEmergencySwitch(active_wan, m, erole, lu, cap, hl)
        can_switch == target /= active_wan /\ (emerg \/ cd = 0 \/ AllowOscillationBug)
        next_wan == IF can_switch THEN target ELSE active_wan
        did_switch == next_wan /= active_wan
        next_flap == flapped \/ (did_switch /\ ~emerg /\ cd > 0)
        next_cd ==
            IF did_switch /\ active_wan /= "none" /\ next_wan /= "none" THEN MaxCooldown
            ELSE cd
        next_tbl == TableFor(next_wan)
        need_wifi == WifiNeeded(priority, m, ws, ms, next_wan, erole, lu, cap, hl)
        next_wlan0 == IF AllowIdleWifiWasteBug THEN (wlan0_enabled \/ need_wifi) ELSE need_wifi
        drop_wifi == ~next_wlan0
        final_lu == IF drop_wifi THEN [lu EXCEPT !["wifi"] = FALSE] ELSE lu
        final_iok == IF drop_wifi THEN [iok EXCEPT !["wifi"] = FALSE] ELSE iok
        final_cap == IF drop_wifi THEN [cap EXCEPT !["wifi"] = FALSE] ELSE cap
        final_hl == IF drop_wifi THEN [hl EXCEPT !["wifi"] = "down"] ELSE hl
        final_fs == IF drop_wifi THEN [fs EXCEPT !["wifi"] = 0] ELSE fs
        final_os == IF drop_wifi THEN [os EXCEPT !["wifi"] = 0] ELSE os
        next_ts_tbl == IF ts_en THEN ts_rule_table ELSE "none"
        next_ts_pend ==
            IF ~ts_en THEN FALSE
            ELSE IF AllowTailscaleDriftBug THEN FALSE
            ELSE (next_ts_tbl /= next_tbl)
        next_attl == IF IsActiveCaptive(next_wan, final_cap, final_hl) THEN attl ELSE 0
        next_doh_redir ==
            IF AllowCaptiveBlackholeBug THEN (doh_cfg /\ next_attl = 0)
            ELSE (doh_cfg /\ next_attl = 0 /\ ~IsActiveCaptive(next_wan, final_cap, final_hl))
        next_vpn_up == vpn_up /\ next_wan /= "none"
        next_ks_blocked ==
            IF AllowKillSwitchLeakBug /\ did_switch THEN FALSE
            ELSE (kill_switch_enabled /\ ~next_vpn_up)
    IN
        /\ mode' = m
        /\ eth_role' = erole
        /\ eth_plugged' = ep
        /\ wifi_saved' = ws
        /\ manual_scan' = ms
        /\ wlan0_enabled' = next_wlan0
        /\ link_up' = final_lu
        /\ inet_ok' = final_iok
        /\ captive' = final_cap
        /\ health' = final_hl
        /\ fail_streak' = final_fs
        /\ ok_streak' = final_os
        /\ active_wan' = next_wan
        /\ route_table' = next_tbl
        /\ cooldown' = next_cd
        /\ flapped' = next_flap
        /\ tailscale_enabled' = ts_en
        /\ ts_rule_table' = next_ts_tbl
        /\ ts_sync_pending' = next_ts_pend
        /\ smdp_dns_stale' = FALSE
        /\ doh_configured' = doh_cfg
        /\ doh_redirect_active' = next_doh_redir
        /\ assist_ttl' = next_attl
        /\ vpn_up' = next_vpn_up
        /\ lan_wan_direct_blocked' = next_ks_blocked
        /\ UNCHANGED <<priority, kill_switch_enabled>>

Init ==
    /\ mode = "auto"
    /\ priority \in PriorityPerms
    /\ eth_role = "wan"
    /\ eth_plugged = FALSE
    /\ wifi_saved = FALSE
    /\ wlan0_enabled = FALSE
    /\ link_up = [w \in Wans |-> w = "cellular"]
    /\ inet_ok = [w \in Wans |-> w = "cellular"]
    /\ captive = [w \in Wans |-> FALSE]
    /\ health = [w \in Wans |-> IF w = "cellular" THEN "healthy" ELSE "down"]
    /\ fail_streak = [w \in Wans |-> 0]
    /\ ok_streak = [w \in Wans |-> 0]
    /\ cooldown = 0
    /\ active_wan = "cellular"
    /\ route_table = "ccmni0"
    /\ tailscale_enabled = CheckTailscale
    /\ ts_rule_table = IF CheckTailscale THEN "ccmni0" ELSE "none"
    /\ ts_sync_pending = FALSE
    /\ smdp_dns_stale = FALSE
    /\ doh_configured = CheckDoh
    /\ doh_redirect_active = CheckDoh
    /\ assist_ttl = 0
    /\ flapped = FALSE
    /\ manual_scan = FALSE
    /\ kill_switch_enabled = FALSE
    /\ vpn_up = FALSE
    /\ lan_wan_direct_blocked = FALSE

\* --- User / Configuration Events ---

SetMode(m) ==
    /\ m \in Modes
    /\ m /= mode
    /\ (m = "ethernet_only" => eth_role = "wan")
    /\ Reconcile(m, eth_role, eth_plugged, wifi_saved, manual_scan,
                 link_up, inet_ok, captive, health, fail_streak, ok_streak,
                 cooldown, tailscale_enabled, doh_configured, assist_ttl)

SetEthRole(r) ==
    /\ r \in EthRoles
    /\ r /= eth_role
    /\ IF r = "lan_tether" THEN
           IF AllowEthDualRoleBug THEN
               Reconcile(mode, r, eth_plugged, wifi_saved, manual_scan,
                         link_up, inet_ok, captive, health, fail_streak, ok_streak,
                         cooldown, tailscale_enabled, doh_configured, assist_ttl)
           ELSE
               /\ mode /= "ethernet_only"
               /\ Reconcile(mode, r, eth_plugged, wifi_saved, manual_scan,
                            [link_up EXCEPT !["ethernet"] = FALSE],
                            [inet_ok EXCEPT !["ethernet"] = FALSE],
                            [captive EXCEPT !["ethernet"] = FALSE],
                            [health EXCEPT !["ethernet"] = "down"],
                            [fail_streak EXCEPT !["ethernet"] = 0],
                            [ok_streak EXCEPT !["ethernet"] = 0],
                            cooldown, tailscale_enabled, doh_configured, assist_ttl)
       ELSE
           Reconcile(mode, r, eth_plugged, wifi_saved, manual_scan,
                     link_up, inet_ok, captive, health, fail_streak, ok_streak,
                     cooldown, tailscale_enabled, doh_configured, assist_ttl)

SetWifiSaved(s) ==
    /\ s \in BOOLEAN
    /\ s /= wifi_saved
    /\ LET lu == IF s THEN link_up ELSE [link_up EXCEPT !["wifi"] = FALSE]
           iok == IF s THEN inet_ok ELSE [inet_ok EXCEPT !["wifi"] = FALSE]
           cap == IF s THEN captive ELSE [captive EXCEPT !["wifi"] = FALSE]
           hl == IF s THEN health ELSE [health EXCEPT !["wifi"] = "down"]
           fs == IF s THEN fail_streak ELSE [fail_streak EXCEPT !["wifi"] = 0]
           os == IF s THEN ok_streak ELSE [ok_streak EXCEPT !["wifi"] = 0]
       IN Reconcile(mode, eth_role, eth_plugged, s, manual_scan,
                    lu, iok, cap, hl, fs, os,
                    cooldown, tailscale_enabled, doh_configured, assist_ttl)

StartManualScan ==
    /\ ~manual_scan
    /\ Reconcile(mode, eth_role, eth_plugged, wifi_saved, TRUE,
                 link_up, inet_ok, captive, health, fail_streak, ok_streak,
                 cooldown, tailscale_enabled, doh_configured, assist_ttl)

FinishManualScan ==
    /\ manual_scan
    /\ Reconcile(mode, eth_role, eth_plugged, wifi_saved, FALSE,
                 link_up, inet_ok, captive, health, fail_streak, ok_streak,
                 cooldown, tailscale_enabled, doh_configured, assist_ttl)

ToggleTailscale ==
    /\ CheckTailscale
    /\ LET next_en == ~tailscale_enabled IN
       Reconcile(mode, eth_role, eth_plugged, wifi_saved, manual_scan,
                 link_up, inet_ok, captive, health, fail_streak, ok_streak,
                 cooldown, next_en, doh_configured, assist_ttl)

ToggleDoh ==
    /\ CheckDoh
    /\ LET next_doh == ~doh_configured IN
       Reconcile(mode, eth_role, eth_plugged, wifi_saved, manual_scan,
                 link_up, inet_ok, captive, health, fail_streak, ok_streak,
                 cooldown, tailscale_enabled, next_doh, assist_ttl)

StartCaptiveAssist ==
    /\ CheckDoh
    /\ IsActiveCaptive(active_wan, captive, health)
    /\ assist_ttl = 0
    /\ Reconcile(mode, eth_role, eth_plugged, wifi_saved, manual_scan,
                 link_up, inet_ok, captive, health, fail_streak, ok_streak,
                 cooldown, tailscale_enabled, doh_configured, MaxAssistTtl)

TickAssistTtl ==
    /\ CheckDoh
    /\ assist_ttl > 0
    /\ Reconcile(mode, eth_role, eth_plugged, wifi_saved, manual_scan,
                 link_up, inet_ok, captive, health, fail_streak, ok_streak,
                 cooldown, tailscale_enabled, doh_configured, assist_ttl - 1)

TickCooldown ==
    /\ cooldown > 0
    /\ Reconcile(mode, eth_role, eth_plugged, wifi_saved, manual_scan,
                 link_up, inet_ok, captive, health, fail_streak, ok_streak,
                 cooldown - 1, tailscale_enabled, doh_configured, assist_ttl)

\* --- Netlink Watchdog (Tailscale pref 5240) ---

SyncTailscaleRule ==
    /\ CheckTailscale
    /\ tailscale_enabled
    /\ ts_sync_pending
    /\ ts_rule_table' = route_table
    /\ ts_sync_pending' = FALSE
    /\ UNCHANGED <<mode, priority, eth_role, eth_plugged, wifi_saved, wlan0_enabled,
                   link_up, inet_ok, captive, health, fail_streak, ok_streak,
                   cooldown, active_wan, route_table, tailscale_enabled,
                   smdp_dns_stale, doh_configured, doh_redirect_active,
                   assist_ttl, flapped, manual_scan,
                   kill_switch_enabled, vpn_up, lan_wan_direct_blocked>>

\* --- VPN Kill-Switch & Android netd Reset Events ---

ToggleKillSwitch ==
    /\ CheckKillSwitch
    /\ LET next_ks == ~kill_switch_enabled IN
       /\ kill_switch_enabled' = next_ks
       /\ lan_wan_direct_blocked' = (next_ks /\ ~vpn_up)
       /\ UNCHANGED <<mode, priority, eth_role, eth_plugged, wifi_saved, wlan0_enabled,
                      link_up, inet_ok, captive, health, fail_streak, ok_streak,
                      cooldown, active_wan, route_table, tailscale_enabled,
                      ts_rule_table, ts_sync_pending, smdp_dns_stale,
                      doh_configured, doh_redirect_active, assist_ttl,
                      flapped, manual_scan, vpn_up>>

VpnConnect ==
    /\ CheckKillSwitch
    /\ ~vpn_up
    /\ active_wan /= "none"
    /\ vpn_up' = TRUE
    /\ lan_wan_direct_blocked' = FALSE
    /\ UNCHANGED <<mode, priority, eth_role, eth_plugged, wifi_saved, wlan0_enabled,
                   link_up, inet_ok, captive, health, fail_streak, ok_streak,
                   cooldown, active_wan, route_table, tailscale_enabled,
                   ts_rule_table, ts_sync_pending, smdp_dns_stale,
                   doh_configured, doh_redirect_active, assist_ttl,
                   flapped, manual_scan, kill_switch_enabled>>

VpnDisconnect ==
    /\ CheckKillSwitch
    /\ vpn_up
    /\ vpn_up' = FALSE
    /\ lan_wan_direct_blocked' =
           IF AllowKillSwitchLeakBug THEN FALSE ELSE kill_switch_enabled
    /\ UNCHANGED <<mode, priority, eth_role, eth_plugged, wifi_saved, wlan0_enabled,
                   link_up, inet_ok, captive, health, fail_streak, ok_streak,
                   cooldown, active_wan, route_table, tailscale_enabled,
                   ts_rule_table, ts_sync_pending, smdp_dns_stale,
                   doh_configured, doh_redirect_active, assist_ttl,
                   flapped, manual_scan, kill_switch_enabled>>

NetdReset ==
    /\ CheckKillSwitch
    /\ kill_switch_enabled
    /\ lan_wan_direct_blocked' =
           IF AllowKillSwitchLeakBug THEN FALSE ELSE ~vpn_up
    /\ UNCHANGED <<mode, priority, eth_role, eth_plugged, wifi_saved, wlan0_enabled,
                   link_up, inet_ok, captive, health, fail_streak, ok_streak,
                   cooldown, active_wan, route_table, tailscale_enabled,
                   ts_rule_table, ts_sync_pending, smdp_dns_stale,
                   doh_configured, doh_redirect_active, assist_ttl,
                   flapped, manual_scan, kill_switch_enabled, vpn_up>>

\* --- Hardware / Environment & Probe Events ---

EthPlug ==
    /\ ~eth_plugged
    /\ Reconcile(mode, eth_role, TRUE, wifi_saved, manual_scan,
                 link_up, inet_ok, captive, health, fail_streak, ok_streak,
                 cooldown, tailscale_enabled, doh_configured, assist_ttl)

EthUnplug ==
    /\ eth_plugged
    /\ Reconcile(mode, eth_role, FALSE, wifi_saved, manual_scan,
                 [link_up EXCEPT !["ethernet"] = FALSE],
                 [inet_ok EXCEPT !["ethernet"] = FALSE],
                 [captive EXCEPT !["ethernet"] = FALSE],
                 [health EXCEPT !["ethernet"] = "down"],
                 [fail_streak EXCEPT !["ethernet"] = 0],
                 [ok_streak EXCEPT !["ethernet"] = 0],
                 cooldown, tailscale_enabled, doh_configured, assist_ttl)

WanLinkUp(w) ==
    /\ w \in Wans
    /\ ~link_up[w]
    /\ w = "ethernet" => (eth_plugged /\ eth_role = "wan")
    /\ w = "wifi" => (wlan0_enabled /\ wifi_saved)
    /\ Reconcile(mode, eth_role, eth_plugged, wifi_saved, manual_scan,
                 [link_up EXCEPT ![w] = TRUE],
                 [inet_ok EXCEPT ![w] = TRUE],
                 [captive EXCEPT ![w] = FALSE],
                 [health EXCEPT ![w] = "healthy"],
                 [fail_streak EXCEPT ![w] = 0],
                 [ok_streak EXCEPT ![w] = 0],
                 cooldown, tailscale_enabled, doh_configured, assist_ttl)

WanLinkDown(w) ==
    /\ w \in Wans
    /\ link_up[w]
    /\ Reconcile(mode, eth_role, eth_plugged, wifi_saved, manual_scan,
                 [link_up EXCEPT ![w] = FALSE],
                 [inet_ok EXCEPT ![w] = FALSE],
                 [captive EXCEPT ![w] = FALSE],
                 [health EXCEPT ![w] = "down"],
                 [fail_streak EXCEPT ![w] = 0],
                 [ok_streak EXCEPT ![w] = 0],
                 cooldown, tailscale_enabled, doh_configured, assist_ttl)

EnvLoseInternet(w) ==
    /\ w \in Wans
    /\ link_up[w]
    /\ inet_ok[w]
    /\ ~captive[w]
    /\ Reconcile(mode, eth_role, eth_plugged, wifi_saved, manual_scan,
                 link_up,
                 [inet_ok EXCEPT ![w] = FALSE],
                 captive,
                 health,
                 [fail_streak EXCEPT ![w] = 0],
                 [ok_streak EXCEPT ![w] = 0],
                 cooldown, tailscale_enabled, doh_configured, assist_ttl)

EnvRestoreInternet(w) ==
    /\ w \in Wans
    /\ link_up[w]
    /\ ~inet_ok[w]
    /\ ~captive[w]
    /\ Reconcile(mode, eth_role, eth_plugged, wifi_saved, manual_scan,
                 link_up,
                 [inet_ok EXCEPT ![w] = TRUE],
                 captive,
                 health,
                 [fail_streak EXCEPT ![w] = 0],
                 [ok_streak EXCEPT ![w] = 0],
                 cooldown, tailscale_enabled, doh_configured, assist_ttl)

EnvCaptiveDetected(w) ==
    /\ w \in {"wifi", "ethernet"}
    /\ link_up[w]
    /\ ~captive[w]
    /\ Reconcile(mode, eth_role, eth_plugged, wifi_saved, manual_scan,
                 link_up,
                 [inet_ok EXCEPT ![w] = FALSE],
                 [captive EXCEPT ![w] = TRUE],
                 [health EXCEPT ![w] = "captive"],
                 [fail_streak EXCEPT ![w] = 0],
                 [ok_streak EXCEPT ![w] = 0],
                 cooldown, tailscale_enabled, doh_configured, assist_ttl)

EnvCaptiveCleared(w) ==
    /\ w \in {"wifi", "ethernet"}
    /\ link_up[w]
    /\ captive[w]
    /\ Reconcile(mode, eth_role, eth_plugged, wifi_saved, manual_scan,
                 link_up,
                 [inet_ok EXCEPT ![w] = TRUE],
                 [captive EXCEPT ![w] = FALSE],
                 [health EXCEPT ![w] = "healthy"],
                 [fail_streak EXCEPT ![w] = 0],
                 [ok_streak EXCEPT ![w] = 0],
                 cooldown, tailscale_enabled, doh_configured, assist_ttl)

ProbeFail(w) ==
    /\ w \in Wans
    /\ link_up[w]
    /\ ~inet_ok[w]
    /\ ~captive[w]
    /\ health[w] = "healthy"
    /\ LET next_f == fail_streak[w] + 1
           confirmed == next_f >= FailThreshold
           next_hl == IF confirmed THEN "no_data" ELSE "healthy"
           next_fs == IF confirmed THEN 0 ELSE next_f
       IN Reconcile(mode, eth_role, eth_plugged, wifi_saved, manual_scan,
                    link_up, inet_ok, captive,
                    [health EXCEPT ![w] = next_hl],
                    [fail_streak EXCEPT ![w] = next_fs],
                    [ok_streak EXCEPT ![w] = 0],
                    cooldown, tailscale_enabled, doh_configured, assist_ttl)

ProbeOk(w) ==
    /\ w \in Wans
    /\ link_up[w]
    /\ inet_ok[w]
    /\ ~captive[w]
    /\ health[w] = "no_data"
    /\ LET next_ok == ok_streak[w] + 1
           recovered == next_ok >= RecoverThreshold
           next_hl == IF recovered THEN "healthy" ELSE "no_data"
           next_os == IF recovered THEN 0 ELSE next_ok
       IN Reconcile(mode, eth_role, eth_plugged, wifi_saved, manual_scan,
                    link_up, inet_ok, captive,
                    [health EXCEPT ![w] = next_hl],
                    [fail_streak EXCEPT ![w] = 0],
                    [ok_streak EXCEPT ![w] = next_os],
                    cooldown, tailscale_enabled, doh_configured, assist_ttl)

Next ==
    \/ \E m \in Modes : SetMode(m)
    \/ \E r \in EthRoles : SetEthRole(r)
    \/ \E s \in BOOLEAN : SetWifiSaved(s)
    \/ StartManualScan
    \/ FinishManualScan
    \/ ToggleTailscale
    \/ ToggleDoh
    \/ StartCaptiveAssist
    \/ TickAssistTtl
    \/ TickCooldown
    \/ SyncTailscaleRule
    \/ ToggleKillSwitch
    \/ VpnConnect
    \/ VpnDisconnect
    \/ NetdReset
    \/ EthPlug
    \/ EthUnplug
    \/ \E w \in Wans : WanLinkUp(w)
    \/ \E w \in Wans : WanLinkDown(w)
    \/ \E w \in Wans : EnvLoseInternet(w)
    \/ \E w \in Wans : EnvRestoreInternet(w)
    \/ \E w \in {"wifi", "ethernet"} : EnvCaptiveDetected(w)
    \/ \E w \in {"wifi", "ethernet"} : EnvCaptiveCleared(w)
    \/ \E w \in Wans : ProbeFail(w)
    \/ \E w \in Wans : ProbeOk(w)

Spec == Init /\ [][Next]_vars

\* --- Invariants ---

TypeOK ==
    /\ mode \in Modes
    /\ priority \in PriorityPerms
    /\ eth_role \in EthRoles
    /\ eth_plugged \in BOOLEAN
    /\ wifi_saved \in BOOLEAN
    /\ wlan0_enabled \in BOOLEAN
    /\ link_up \in [Wans -> BOOLEAN]
    /\ inet_ok \in [Wans -> BOOLEAN]
    /\ captive \in [Wans -> BOOLEAN]
    /\ health \in [Wans -> HealthStates]
    /\ fail_streak \in [Wans -> 0..FailThreshold]
    /\ ok_streak \in [Wans -> 0..RecoverThreshold]
    /\ cooldown \in 0..MaxCooldown
    /\ active_wan \in (Wans \cup {"none"})
    /\ route_table \in RouteTables
    /\ tailscale_enabled \in BOOLEAN
    /\ ts_rule_table \in RouteTables
    /\ ts_sync_pending \in BOOLEAN
    /\ smdp_dns_stale \in BOOLEAN
    /\ doh_configured \in BOOLEAN
    /\ doh_redirect_active \in BOOLEAN
    /\ assist_ttl \in 0..MaxAssistTtl
    /\ flapped \in BOOLEAN
    /\ manual_scan \in BOOLEAN
    /\ kill_switch_enabled \in BOOLEAN
    /\ vpn_up \in BOOLEAN
    /\ lan_wan_direct_blocked \in BOOLEAN

SingleActiveWanAndRoute ==
    /\ route_table = TableFor(active_wan)
    /\ active_wan /= "none" => link_up[active_wan]

EthernetRoleMutuallyExclusive ==
    eth_role = "lan_tether" =>
        /\ active_wan /= "ethernet"
        /\ route_table /= "eth0"
        /\ ~link_up["ethernet"]
        /\ mode /= "ethernet_only"

ModeLockRespected ==
    /\ mode = "cellular_only" => active_wan \in {"cellular", "none"}
    /\ mode = "wifi_only" => active_wan \in {"wifi", "none"}
    /\ mode = "ethernet_only" => active_wan \in {"ethernet", "none"}

NoDataCellularNeverBeatsHealthyFallback ==
    (mode = "auto" /\ active_wan = "cellular" /\ health["cellular"] /= "healthy") =>
        ~\E w \in {"ethernet", "wifi"} :
            IsHealthyUsable(w, mode, eth_role, link_up, captive, health)

CaptivePortalNeverBlackholesTraffic ==
    /\ (assist_ttl > 0 => ~doh_redirect_active)
    /\ IsActiveCaptive(active_wan, captive, health) =>
        /\ ~doh_redirect_active
        /\ ~\E w \in Wans :
            IsHealthyUsable(w, mode, eth_role, link_up, captive, health)

TailscaleRuleConvergesToActiveWan ==
    /\ tailscale_enabled =>
        /\ (~ts_sync_pending => ts_rule_table = route_table)
        /\ (ts_sync_pending => ts_rule_table /= route_table)
    /\ ~tailscale_enabled =>
        /\ ~ts_sync_pending
        /\ ts_rule_table = "none"

SmdpDnsInvalidatedOnWanSwitch ==
    ~smdp_dns_stale

ZeroIdleWifiOverhead ==
    ~WifiNeeded(priority, mode, wifi_saved, manual_scan, active_wan, eth_role, link_up, captive, health) =>
        ~wlan0_enabled

HysteresisPreventsFlapping ==
    ~flapped

KillSwitchNoLeak ==
    (kill_switch_enabled /\ ~vpn_up) => lan_wan_direct_blocked

====
