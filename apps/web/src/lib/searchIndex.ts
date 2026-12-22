import type { SectionId } from "@/lib/navigation";

export interface SearchIndexItem {
  readonly id: string;
  readonly title: string;
  readonly section: string;
  readonly sectionId: SectionId;
  readonly path: string;
  readonly cardTitle?: string;
  readonly keywords: readonly string[];
  readonly quickJump?: boolean;
}

// Format per line: id\ttitle\tsection\tsectionId\tpath\tcardTitle\tkeywords(comma)\tquickJump(1)
const RAW_SEARCH_DATA = `
device-name\tDevice Name\tSettings > General & Power\tsettings\t/settings/general\tDevice Identity\trename,identity,hostname,router name,la7\t1
profiles-backup\tProfiles & Backup\tSettings > General & Power\tsettings\t/settings/general\tProfiles & Backup\tbackup,restore,export,import,profile,snapshot,json\t1
reboot-reset\tReboot & Reset Modem\tSettings > General & Power\tsettings\t/settings/general\tAgent Health & Power Controls\treboot,restart,reset modem,health,rss,uptime,power
smart-charging\tSmart Charging & Battery Cap\tSettings > Battery & Thermals\tsettings\t/settings/battery\tBattery & Smart Charging\tbattery,charge,charging,cap,limit,desk,50%,60%,80%,bypass\t1
top-up\tTop-Up 100% Before Travel\tSettings > Battery & Thermals\tsettings\t/settings/battery\tBattery & Smart Charging\ttop up,full charge,100%,travel charge
thermal-governor\tThermal Governor & Power Profile\tSettings > Battery & Thermals\tsettings\t/settings/battery\tUnified Thermal Governor\tthermal,governor,throttle,cpu,eco,balanced,performance,heat,cooldown
power-hardware\tUSB-PD & Power Hardware\tSettings > Battery & Thermals\tsettings\t/settings/battery\tPower & USB Hardware\tusb,pd,watt,vbus,vsys,ibus,hub,voltage,current
thermal-zones\tThermal Sensors\tSettings > Battery & Thermals\tsettings\t/settings/battery\tThermal Zones\ttemperature,temp,sensor,pa,cpu temp,battery temp
front-lcd\tFront LCD & Stealth Mode\tSettings > Display & Buttons\tsettings\t/settings/hardware\tFront 240x320 LCD\tlcd,screen,display,brightness,timeout,stealth,otp overlay
hardware-buttons\tHardware Buttons Remap\tSettings > Display & Buttons\tsettings\t/settings/hardware\tPhysical Buttons\tbutton,key,remap,power button,side button,chord,double tap
admin-password\tAdmin Password\tSettings > Security & Pairing\tsettings\t/settings/security\tChange Admin Password\tpassword,login,auth,security,change password
ios-pairing\tiOS Companion Pairing QR\tSettings > Security & Pairing\tsettings\t/settings/security\tiOS Companion Pairing\tpair,qr,iphone,ios,token,bearer,companion
software-update\tSoftware Update (OTA)\tSettings > Software Update\tsettings\t/settings/updates\tSoftware Update\tota,update,firmware,version,rollback,channel,upgrade
system-cleanup\tSystem Cleanup (Debloat)\tSettings > System Cleanup\tsettings\t/settings/cleanup\tReversible Stock Debloat\tdebloat,cleanup,ram,services,packages,memory,optimize
speedtest\tSpeedtest & Bufferbloat\tSettings > Network Tools\tsettings\t/settings/tools\tOn-Demand Speedtest\tspeedtest,speed,bufferbloat,latency,bandwidth,rtt
net-inspector\tRouting & DNS Plane Inspector\tSettings > Network Tools\tsettings\t/settings/tools\tRouting & DNS Plane\trouting,ip rule,iptables,dns plane,inspector,diagnostics
diagnostics-bundle\tDiagnostics Bundle\tSettings > Logs & Telemetry\tsettings\t/settings/logs\tRedacted Diagnostics Bundle\tlogs,diagnostics,bundle,support,export logs,crash
observability\tOpenTelemetry (OTLP)\tSettings > Logs & Telemetry\tsettings\t/settings/logs\tOpenTelemetry (OTLP)\totel,otlp,opentelemetry,telemetry,tracing,metrics
tailscale\tTailscale VPN\tServices > VPN\tservices\t/services/vpn\tAccount & Routing\ttailscale,exit node,vpn,tailnet,mesh,ipv6 leak
wireguard\tWireGuard VPN\tServices > VPN\tservices\t/services/vpn\tWireGuard VPN\twireguard,wg,tunnel,conf,vpn,kill switch
doh\tDNS-over-HTTPS (DoH)\tServices > DNS & Firewall\tservices\t/services/dns\tDNS-over-HTTPS\tdns,doh,cloudflare,quad9,nextdns,privacy,resolver
adblock\tAdblock & DNS Filtering\tServices > DNS & Firewall\tservices\t/services/dns\tDNS Adblock\tadblock,blocklist,ads,dns filter,allowlist,denylist
firewall\tFirewall & Port Forwarding\tServices > DNS & Firewall\tservices\t/services/dns\tFirewall & Port Forwarding\tfirewall,port forward,dmz,block ip,nat
scheduler\tNightly Reboot & Schedule Rules\tServices > Automation\tservices\t/services/automation\tNightly Maintenance Scheduler\tschedule,scheduler,cron,nightly reboot,automation,timer,rule
alerts\tNotifications & Router Alerts\tServices > Automation\tservices\t/services/automation\tNotifications\talerts,notifications,push,bark,ntfy,webhook,smtp,pwa push,apns\t1
plugins\tPlugins\tServices > Plugins\tservices\t/services/plugins\t\tplugin,plugins,sidecar,manifest,extensions
esim\teSIM Download & Profiles\tInternet > Cellular & SIM\tinternet\t/internet/esim\tSIM Slot & eSIM\tesim,sim,euicc,download,lpa,smdp,profile,switch sim
auto-sim\tAuto-SIM Failover\tInternet > Cellular & SIM\tinternet\t/internet/esim\tAuto-SIM Failover\tauto sim,roaming,mcc,failover sim,quota switch
bands-rf\t5G NR Mode & Band Lock\tInternet > Bands & RF\tinternet\t/internet/radio\tRF & Radio Policy\t5g,nr,sa,nsa,lte,band,band lock,cell lock,airplane,radio
signal-opt\tSignal Optimization\tInternet > Bands & RF\tinternet\t/internet/radio\tSignal Optimization\tsignal,rf auto,self heal,sweep,rsrp,sinr,apn,carrier
multi-wan\tMulti-WAN Failover Policy\tInternet > Multi-WAN\tinternet\t/internet/wan\tFailover Policy\twan,failover,multi wan,priority,cellular only,wifi only
wifi-repeater\tWi-Fi Repeater & Captive Portal\tInternet > Multi-WAN\tinternet\t/internet/wan\tWi-Fi Repeater\trepeater,captive portal,hotel wifi,mac clone,sta,scan wifi
ethernet-role\tEthernet Role & Quiet AP\tInternet > Multi-WAN\tinternet\t/internet/wan\tEthernet & USB Tethering\tethernet,usb tether,rndis,lan out,wan in,quiet ap
sms-messages\tSMS Messages\tInternet > SMS\tinternet\t/internet/sms\tMessages\tsms,messages,text,otp,inbox,send sms
sms-forwarding\tSMS & OTP Forwarding\tInternet > SMS\tinternet\t/internet/sms?forwarding=1\tSMS & OTP Forwarding\tforwarding,sms forward,otp forward,bark,ntfy,webhook,smtp,retry queue\t1
at-console\tAT Command Console\tInternet > AT Console\tinternet\t/internet/at\tDirect rild-atci Console\tat,at command,rild,console,baseband,modem
clients\tConnected Clients\tNetwork > Clients\tnetwork\t/network/clients\tConnected Clients\tclients,devices,dhcp,block device,connected,lan
wifi-ap\tWi-Fi Access Point (SSID & Password)\tNetwork > Wi-Fi AP\tnetwork\t/network/wifi\tWi-Fi Access Point\twifi,wi-fi,ssid,wifi password,wpa,band,channel,softap,hotspot,qr\t1
topology\tNetwork Topology\tNetwork > Topology\tnetwork\t/network/topology\tEnd-to-End Link Topology\ttopology,diagram,links,interfaces
traffic-quotas\tCellular Data Quotas & QoS\tNetwork > Traffic & QoS\tnetwork\t/network/traffic\tCellular Data Quotas\tquota,data limit,usage,traffic,qos,ttl,dataplane,billing day
`.trim();

export const SETTINGS_SEARCH_INDEX: readonly SearchIndexItem[] = RAW_SEARCH_DATA.split("\n").map((line) => {
  const [id, title, section, sectionId, path, cardTitle, kw, qj] = line.split("\t");
  return {
    id,
    title,
    section,
    sectionId: sectionId as SectionId,
    path,
    ...(cardTitle ? { cardTitle } : {}),
    keywords: kw.split(","),
    ...(qj ? { quickJump: true } : {}),
  };
});

interface PreindexedEntry {
  readonly item: SearchIndexItem;
  readonly titleLower: string;
  readonly titleWords: readonly string[];
  readonly sectionLower: string;
  readonly keywordsLower: readonly string[];
  readonly keywordSet: ReadonlySet<string>;
  readonly haystack: string;
  readonly order: number;
}

interface CompiledIndex {
  readonly entries: readonly PreindexedEntry[];
  readonly quickJumps: readonly SearchIndexItem[];
}

const compiledCache = new WeakMap<readonly SearchIndexItem[], CompiledIndex>();

function compileIndex(items: readonly SearchIndexItem[]): CompiledIndex {
  const cached = compiledCache.get(items);
  if (cached) return cached;
  const quickJumps: SearchIndexItem[] = [];
  const raw = items.map((item) => {
    if (item.quickJump && quickJumps.length < 6) quickJumps.push(item);
    const titleLower = item.title.toLowerCase();
    const sectionLower = item.section.toLowerCase();
    const keywordsLower = item.keywords.map((k) => k.toLowerCase());
    return {
      item,
      titleLower,
      titleWords: titleLower.split(/[^a-z0-9]+/),
      sectionLower,
      keywordsLower,
      keywordSet: new Set(keywordsLower),
      haystack: `${titleLower}\0${sectionLower}\0${keywordsLower.join("\0")}`,
      order: 0,
    };
  });
  raw.sort(
    (a, b) =>
      (b.item.quickJump ? 1 : 0) - (a.item.quickJump ? 1 : 0) || a.item.title.localeCompare(b.item.title),
  );
  for (let i = 0; i < raw.length; i += 1) raw[i].order = i;
  const compiled: CompiledIndex = { entries: raw, quickJumps };
  compiledCache.set(items, compiled);
  return compiled;
}

function scoreToken(entry: PreindexedEntry, token: string): number {
  if (!entry.haystack.includes(token)) return 0;
  if (entry.titleLower.startsWith(token)) return 100;
  let prefixHit = false;
  for (let i = 0; i < entry.titleWords.length; i += 1) {
    const w = entry.titleWords[i];
    if (w === token) return 85;
    if (!prefixHit && w.startsWith(token)) prefixHit = true;
  }
  if (prefixHit) return 70;
  if (entry.titleLower.includes(token)) return 55;
  if (entry.keywordSet.has(token)) return 45;
  if (entry.sectionLower.includes(token)) return 30;
  for (let i = 0; i < entry.keywordsLower.length; i += 1) {
    if (entry.keywordsLower[i].includes(token)) return 25;
  }
  return 0;
}

export function searchSettings(
  query: string,
  items: readonly SearchIndexItem[] = SETTINGS_SEARCH_INDEX,
): readonly SearchIndexItem[] {
  const compiled = compileIndex(items);
  const trimmed = query.trim();
  if (!trimmed) return compiled.quickJumps;
  const lower = trimmed.toLowerCase();
  const tokens = lower.includes(" ") ? lower.split(/\s+/) : null;
  const scored: Array<{ entry: PreindexedEntry; score: number }> = [];
  const entries = compiled.entries;
  for (let i = 0; i < entries.length; i += 1) {
    const entry = entries[i];
    if (tokens === null) {
      const score = scoreToken(entry, lower);
      if (score > 0) scored.push({ entry, score });
    } else {
      let score = 0;
      let ok = true;
      for (let t = 0; t < tokens.length; t += 1) {
        const s = scoreToken(entry, tokens[t]);
        if (s === 0) {
          ok = false;
          break;
        }
        score += s;
      }
      if (ok) scored.push({ entry, score });
    }
  }
  if (scored.length === 0) return [];
  scored.sort((a, b) => b.score - a.score || a.entry.order - b.entry.order);
  const limit = Math.min(8, scored.length);
  const out: SearchIndexItem[] = new Array(limit);
  for (let i = 0; i < limit; i += 1) out[i] = scored[i].entry.item;
  return out;
}
