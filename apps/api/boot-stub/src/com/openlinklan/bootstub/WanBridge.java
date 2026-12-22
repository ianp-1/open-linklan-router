package com.openlinklan.bootstub;

import android.content.Context;
import android.content.Intent;
import android.net.ConnectivityManager;
import android.net.LinkProperties;
import android.net.Network;
import android.net.NetworkCapabilities;
import android.net.ProxyInfo;
import android.net.Uri;
import android.net.wifi.ScanResult;
import android.net.wifi.WifiConfiguration;
import android.net.wifi.WifiManager;
import android.util.Log;

import org.json.JSONArray;
import org.json.JSONObject;

import java.lang.reflect.Field;
import java.lang.reflect.Method;
import java.lang.reflect.Proxy;
import java.net.InetAddress;
import java.util.ArrayList;
import java.util.List;
import java.util.Locale;
import java.util.concurrent.CountDownLatch;
import java.util.concurrent.TimeUnit;
import java.util.concurrent.atomic.AtomicBoolean;

@SuppressWarnings("deprecation")
final class WanBridge {
    private static final int[] TRANSPORT_TYPES = {
        NetworkCapabilities.TRANSPORT_ETHERNET, NetworkCapabilities.TRANSPORT_WIFI,
        NetworkCapabilities.TRANSPORT_CELLULAR, NetworkCapabilities.TRANSPORT_VPN,
        NetworkCapabilities.TRANSPORT_BLUETOOTH, NetworkCapabilities.TRANSPORT_WIFI_AWARE,
        NetworkCapabilities.TRANSPORT_LOWPAN
    };
    private static final String[] TRANSPORT_NAMES = {
        "ethernet", "wifi", "cellular", "vpn", "bluetooth", "wifi_aware", "lowpan"
    };

    private WanBridge() {}

    static void handleSetEthTether(Context context, Intent intent) {
        boolean enabled = intent.getBooleanExtra("enabled", false);
        boolean ok = false;
        try {
            ok = ControlReceiver.setTetheringEnabled(context, ControlReceiver.TETHERING_ETHERNET, enabled, false);
        } catch (Throwable t) {
            Log.e(ControlReceiver.TAG, "setEthTether failed", t);
        }
        final boolean resultOk = ok;
        ReplyBridge.writeJsonReply(intent.getStringExtra("out_file"), "setEthTether reply failed",
                () -> new JSONObject().put("ok", resultOk).put("enabled", enabled));
    }

    @SuppressWarnings({"unchecked", "rawtypes"})
    static void handleSetEthIpConfig(Context context, Intent intent) {
        String ifaceRaw = intent.getStringExtra("iface");
        String iface = (ifaceRaw == null || ifaceRaw.trim().isEmpty()) ? "eth0" : ifaceRaw.trim();
        String modeRaw = intent.getStringExtra("mode");
        String mode = modeRaw == null ? "" : modeRaw.trim().toLowerCase(Locale.ROOT);
        boolean ok = false;
        String err = null;
        try {
            if (!"dhcp".equals(mode) && !"static".equals(mode)) throw new IllegalArgumentException("mode must be dhcp or static");
            Object ethMgr = context.getSystemService("ethernet");
            if (ethMgr == null) throw new IllegalStateException("ethernet service unavailable");
            Class<?> ipCfgClass = Class.forName("android.net.IpConfiguration");
            Class<?> ipAssignClass = Class.forName("android.net.IpConfiguration$IpAssignment");
            Class<?> proxyClass = Class.forName("android.net.IpConfiguration$ProxySettings");
            Object ipCfg = ipCfgClass.getConstructor().newInstance();
            Object proxyNone = Enum.valueOf((Class<Enum>) proxyClass, "NONE");
            setIpCfgProperty(ipCfgClass, ipCfg, "setProxySettings", "proxySettings", proxyClass, proxyNone);

            if ("dhcp".equals(mode)) {
                Object dhcpAssign = Enum.valueOf((Class<Enum>) ipAssignClass, "DHCP");
                setIpCfgProperty(ipCfgClass, ipCfg, "setIpAssignment", "ipAssignment", ipAssignClass, dhcpAssign);
            } else {
                String cidr = intent.getStringExtra("ipv4_cidr");
                String gwStr = intent.getStringExtra("gateway");
                String dnsCsv = intent.getStringExtra("dns_servers");
                String domains = intent.getStringExtra("domains");
                if (cidr == null || cidr.trim().isEmpty()) throw new IllegalArgumentException("ipv4_cidr is required");
                int slash = cidr.indexOf('/');
                if (slash <= 0 || slash >= cidr.length() - 1) throw new IllegalArgumentException("invalid ipv4_cidr");
                InetAddress ipAddr = parseStrictIpv4(cidr.substring(0, slash).trim());
                int prefix = Integer.parseInt(cidr.substring(slash + 1).trim());
                if (prefix < 1 || prefix > 30) throw new IllegalArgumentException("ipv4_cidr prefix must be 1..30");
                InetAddress gwAddr = parseStrictIpv4(gwStr);
                if (dnsCsv == null || dnsCsv.trim().isEmpty()) throw new IllegalArgumentException("at least one dns server is required");
                ArrayList<InetAddress> dnsAddrs = new ArrayList<>();
                for (String token : dnsCsv.split(",")) {
                    String trimmed = token.trim();
                    if (!trimmed.isEmpty()) dnsAddrs.add(parseStrictIpv4(trimmed));
                }
                if (dnsAddrs.isEmpty() || dnsAddrs.size() > 4) {
                    throw new IllegalArgumentException("dns_servers must contain 1..4 IPv4 entries");
                }
                // Android 11 (API 30) uses direct StaticIpConfiguration fields (Builder is API 33+).
                Class<?> staticClass = Class.forName("android.net.StaticIpConfiguration");
                Object staticCfg = staticClass.getConstructor().newInstance();
                Class<?> linkAddrClass = Class.forName("android.net.LinkAddress");
                Object linkAddr = linkAddrClass.getConstructor(InetAddress.class, int.class).newInstance(ipAddr, prefix);
                staticClass.getField("ipAddress").set(staticCfg, linkAddr);
                staticClass.getField("gateway").set(staticCfg, gwAddr);
                Field dnsField = staticClass.getField("dnsServers");
                Object dnsObj = dnsField.get(staticCfg);
                if (dnsObj instanceof List) ((List<InetAddress>) dnsObj).addAll(dnsAddrs);
                else dnsField.set(staticCfg, new ArrayList<>(dnsAddrs));
                if (domains != null && !domains.trim().isEmpty()) staticClass.getField("domains").set(staticCfg, domains.trim());

                Object staticAssign = Enum.valueOf((Class<Enum>) ipAssignClass, "STATIC");
                setIpCfgProperty(ipCfgClass, ipCfg, "setIpAssignment", "ipAssignment", ipAssignClass, staticAssign);
                setIpCfgProperty(ipCfgClass, ipCfg, "setStaticIpConfiguration", "staticIpConfiguration", staticClass, staticCfg);
            }
            ethMgr.getClass().getMethod("setConfiguration", String.class, ipCfgClass).invoke(ethMgr, iface, ipCfg);
            ok = true;
        } catch (Throwable t) {
            String msg = t.getMessage();
            err = (msg != null && !msg.isEmpty()) ? msg : t.getClass().getSimpleName();
            Log.e(ControlReceiver.TAG, "setEthIpConfig failed: " + t.getClass().getSimpleName());
        }
        final boolean resultOk = ok;
        final String resultMode = mode;
        final String resultErr = err;
        ReplyBridge.writeJsonReply(intent, "setEthIpConfig reply failed", () -> {
            JSONObject obj = new JSONObject().put("ok", resultOk).put("mode", resultMode);
            if (resultErr != null) obj.put("error", resultErr);
            return obj;
        });
    }

    private static void setIpCfgProperty(
            Class<?> cls, Object target, String methodName, String fieldName, Class<?> paramType, Object value) throws Exception {
        try { cls.getMethod(methodName, paramType).invoke(target, value); }
        catch (NoSuchMethodException ignored) { cls.getField(fieldName).set(target, value); }
    }

    private static InetAddress parseStrictIpv4(String raw) throws Exception {
        if (raw == null) throw new IllegalArgumentException("missing IPv4 address");
        String[] parts = raw.trim().split("\\.", -1);
        if (parts.length != 4) throw new IllegalArgumentException("invalid IPv4 address");
        byte[] bytes = new byte[4];
        for (int i = 0; i < 4; i++) {
            if (parts[i].isEmpty() || parts[i].length() > 3) throw new IllegalArgumentException("invalid IPv4 address");
            int v = Integer.parseInt(parts[i]);
            if (v < 0 || v > 255) throw new IllegalArgumentException("invalid IPv4 address");
            bytes[i] = (byte) v;
        }
        return InetAddress.getByAddress(bytes);
    }

    private static WifiManager getWifiManager(Context context) {
        return (WifiManager) context.getApplicationContext().getSystemService(Context.WIFI_SERVICE);
    }

    static void handleWifiScan(Context context, String outFile) {
        WifiManager wm = getWifiManager(context);
        boolean started = false;
        if (wm != null) {
            try { started = wm.startScan(); }
            catch (Throwable t) { Log.w(ControlReceiver.TAG, "wifiScan failed: " + t.getClass().getSimpleName()); }
        }
        if (outFile == null || outFile.isEmpty()) return;
        final boolean scanStarted = started;
        ReplyBridge.writeJsonReply(outFile, "wifiScan reply failed", () -> {
            JSONArray results = new JSONArray();
            if (wm != null) {
                List<ScanResult> list = null;
                try { list = wm.getScanResults(); }
                catch (Throwable t) { Log.w(ControlReceiver.TAG, "wifiGetScanResults failed: " + t.getClass().getSimpleName()); }
                if (list != null) {
                    for (ScanResult sr : list) {
                        if (sr == null) continue;
                        results.put(new JSONObject()
                                .put("ssid", sr.SSID == null ? "" : sr.SSID)
                                .put("bssid", sr.BSSID == null ? "" : sr.BSSID)
                                .put("frequency", sr.frequency)
                                .put("level", sr.level)
                                .put("capabilities", sr.capabilities == null ? "" : sr.capabilities));
                    }
                }
            }
            return new JSONObject().put("started", scanStarted).put("results", results);
        });
    }

    static void handleWifiConnect(Context context, Intent intent) {
        boolean ok = false;
        int networkId = -1;
        try {
            WifiManager wm = getWifiManager(context);
            String ssid = intent.getStringExtra("ssid");
            String passphrase = intent.getStringExtra("passphrase");
            String security = intent.getStringExtra("security");
            String bssid = intent.getStringExtra("bssid");
            boolean hidden = intent.getBooleanExtra("hidden", false);
            boolean disableMacRand = intent.getBooleanExtra("disable_mac_rand", false);
            security = (security == null || security.isEmpty())
                    ? ((passphrase == null || passphrase.isEmpty()) ? "open" : "wpa2")
                    : security.toLowerCase(Locale.ROOT);
            if (wm != null && ssid != null && !ssid.isEmpty() && ensureWifiEnabled(wm)) {
                WifiConfiguration cfg = new WifiConfiguration();
                cfg.SSID = "\"" + ssid + "\"";
                cfg.hiddenSSID = hidden;
                if (disableMacRand) disableMacRandomization(cfg);
                if (bssid != null && !bssid.isEmpty()) cfg.BSSID = bssid;
                if (configureWifiSecurity(cfg, security, passphrase)) {
                    networkId = wm.addNetwork(cfg);
                    if (networkId >= 0) ok = wm.enableNetwork(networkId, true) && wm.reconnect();
                } else {
                    Log.w(ControlReceiver.TAG, "wifiConnect rejected unsupported security or missing passphrase");
                }
            }
        } catch (Throwable t) {
            Log.e(ControlReceiver.TAG, "wifiConnect failed: " + t.getClass().getSimpleName());
        }
        final boolean resultOk = ok;
        final int resultNetId = networkId;
        ReplyBridge.writeJsonReply(intent.getStringExtra("out_file"), "wifiConnect reply failed",
                () -> new JSONObject().put("ok", resultOk).put("network_id", resultNetId));
    }

    private static boolean ensureWifiEnabled(WifiManager wm) throws InterruptedException {
        if (wm.isWifiEnabled()) return true;
        if (!wm.setWifiEnabled(true)) return false;
        for (int i = 0; i < 8; i++) {
            if (wm.isWifiEnabled()) return true;
            Thread.sleep(200);
        }
        return wm.isWifiEnabled();
    }

    private static boolean configureWifiSecurity(WifiConfiguration cfg, String security, String passphrase) {
        if ("open".equals(security)) {
            if (!trySetSecurityParams(cfg, "SECURITY_TYPE_OPEN")) {
                cfg.allowedKeyManagement.clear();
                cfg.allowedKeyManagement.set(WifiConfiguration.KeyMgmt.NONE);
            }
            return true;
        }
        if ("owe".equals(security)) {
            if (!trySetSecurityParams(cfg, "SECURITY_TYPE_OWE")) {
                if (!setKeyMgmtField(cfg, "OWE")) return false;
                setRequirePmf(cfg, true);
            }
            return true;
        }
        if ("wpa2".equals(security)) {
            if (passphrase == null || passphrase.isEmpty()) return false;
            if (!trySetSecurityParams(cfg, "SECURITY_TYPE_PSK")) {
                cfg.allowedKeyManagement.clear();
                cfg.allowedKeyManagement.set(WifiConfiguration.KeyMgmt.WPA_PSK);
            }
            cfg.preSharedKey = formatPsk(passphrase);
            return true;
        }
        if ("wpa3".equals(security)) {
            if (passphrase == null || passphrase.isEmpty()) return false;
            if (!trySetSecurityParams(cfg, "SECURITY_TYPE_SAE")) {
                if (!setKeyMgmtField(cfg, "SAE")) return false;
                setRequirePmf(cfg, true);
            }
            cfg.preSharedKey = formatPsk(passphrase);
            return true;
        }
        return false;
    }

    private static boolean trySetSecurityParams(WifiConfiguration cfg, String fieldName) {
        try {
            int secType = WifiConfiguration.class.getField(fieldName).getInt(null);
            WifiConfiguration.class.getMethod("setSecurityParams", int.class).invoke(cfg, secType);
            return true;
        } catch (Throwable ignored) {
            return false;
        }
    }

    private static boolean setKeyMgmtField(WifiConfiguration cfg, String fieldName) {
        try {
            int val = WifiConfiguration.KeyMgmt.class.getField(fieldName).getInt(null);
            cfg.allowedKeyManagement.clear();
            cfg.allowedKeyManagement.set(val);
            return true;
        } catch (Throwable ignored) {
            return false;
        }
    }

    private static void setRequirePmf(WifiConfiguration cfg, boolean required) {
        try { WifiConfiguration.class.getField("requirePmf").setBoolean(cfg, required); }
        catch (Throwable ignored) {}
    }

    private static void disableMacRandomization(WifiConfiguration cfg) {
        try { WifiConfiguration.class.getField("macRandomizationSetting").setInt(cfg, 0); }
        catch (NoSuchFieldException ignored) {}
        catch (Throwable t) { Log.w(ControlReceiver.TAG, "disableMacRandomization failed: " + t.getClass().getSimpleName()); }
    }

    private static String formatPsk(String passphrase) {
        if (passphrase.length() == 64 && isHexString(passphrase)) return passphrase;
        return "\"" + passphrase + "\"";
    }

    private static boolean isHexString(String s) {
        for (int i = 0; i < s.length(); i++) {
            char ch = s.charAt(i);
            if (!((ch >= '0' && ch <= '9') || (ch >= 'a' && ch <= 'f') || (ch >= 'A' && ch <= 'F'))) return false;
        }
        return true;
    }

    private static String stripQuotes(String s) {
        if (s != null && s.length() >= 2 && s.startsWith("\"") && s.endsWith("\"")) return s.substring(1, s.length() - 1);
        return s == null ? "" : s;
    }

    static void handleWifiDisconnect(Context context, String outFile) {
        WifiManager wm = getWifiManager(context);
        boolean ok = false;
        if (wm != null) {
            try { ok = wm.disconnect(); }
            catch (Throwable t) { Log.e(ControlReceiver.TAG, "wifiDisconnect failed: " + t.getClass().getSimpleName()); }
        }
        final boolean resultOk = ok;
        ReplyBridge.writeJsonReply(outFile, "wifiDisconnect reply failed", () -> new JSONObject().put("ok", resultOk));
    }

    static void handleWifiForget(Context context, Intent intent) {
        int removedCount = 0;
        int lastRemovedId = -1;
        try {
            WifiManager wm = getWifiManager(context);
            if (wm != null) {
                int targetId = intent.getIntExtra("network_id", -1);
                String ssid = intent.getStringExtra("ssid");
                ArrayList<Integer> targets = new ArrayList<>();
                if (targetId >= 0) {
                    targets.add(targetId);
                } else if (ssid != null && !ssid.isEmpty()) {
                    String wanted = stripQuotes(ssid);
                    List<WifiConfiguration> configured = wm.getConfiguredNetworks();
                    if (configured != null) {
                        for (WifiConfiguration cfg : configured) {
                            if (cfg != null && cfg.networkId >= 0 && wanted.equals(stripQuotes(cfg.SSID))) {
                                targets.add(cfg.networkId);
                            }
                        }
                    }
                }
                for (int id : targets) {
                    boolean removed = wm.removeNetwork(id) || invokeWifiForget(wm, id);
                    if (removed) { removedCount++; lastRemovedId = id; }
                }
            }
        } catch (Throwable t) {
            Log.e(ControlReceiver.TAG, "wifiForget failed: " + t.getClass().getSimpleName());
        }
        final boolean resultOk = removedCount > 0;
        final int resultRemoved = removedCount;
        final int resultNetId = lastRemovedId;
        ReplyBridge.writeJsonReply(intent.getStringExtra("out_file"), "wifiForget reply failed", () -> new JSONObject()
                .put("ok", resultOk).put("removed", resultRemoved).put("network_id", resultNetId));
    }

    private static boolean invokeWifiForget(WifiManager wm, int netId) {
        try {
            Class<?> listenerClass = Class.forName("android.net.wifi.WifiManager$ActionListener");
            Method forgetMethod = WifiManager.class.getMethod("forget", int.class, listenerClass);
            AtomicBoolean succeeded = new AtomicBoolean(false);
            CountDownLatch done = new CountDownLatch(1);
            Object listener = Proxy.newProxyInstance(
                    listenerClass.getClassLoader(), new Class<?>[]{listenerClass}, (proxy, method, args) -> {
                        if ("onSuccess".equals(method.getName())) { succeeded.set(true); done.countDown(); }
                        else if ("onFailure".equals(method.getName())) done.countDown();
                        return null;
                    });
            forgetMethod.invoke(wm, netId, listener);
            done.await(1500, TimeUnit.MILLISECONDS);
            return succeeded.get();
        } catch (Throwable t) {
            Log.w(ControlReceiver.TAG, "wifiForget reflection failed: " + t.getClass().getSimpleName());
            return false;
        }
    }

    static JSONObject queryConnectivityJson(Context context) throws Exception {
        ConnectivityManager cm = (ConnectivityManager) context.getSystemService(Context.CONNECTIVITY_SERVICE);
        if (cm == null) return putNetProps(new JSONObject().put("active_iface", JSONObject.NULL), null, null).put("networks", new JSONArray());
        Network active = cm.getActiveNetwork();
        NetworkCapabilities activeCaps = active != null ? cm.getNetworkCapabilities(active) : null;
        LinkProperties activeLp = active != null ? cm.getLinkProperties(active) : null;
        String activeIface = activeLp != null ? activeLp.getInterfaceName() : null;

        JSONArray networks = new JSONArray();
        Network[] all = cm.getAllNetworks();
        if (all != null) {
            for (Network net : all) {
                if (net == null) continue;
                LinkProperties lp = cm.getLinkProperties(net);
                String iface = lp != null ? lp.getInterfaceName() : null;
                if (!isTrackedWanIface(iface)) continue;
                boolean isDefault = active != null && active.equals(net);
                JSONObject entry = new JSONObject().put("iface", iface).put("is_default", isDefault).put("active", isDefault);
                networks.put(putNetProps(entry, cm.getNetworkCapabilities(net), lp));
            }
        }
        return putNetProps(new JSONObject().put("active_iface", activeIface != null ? activeIface : JSONObject.NULL),
                activeCaps, activeLp).put("networks", networks);
    }

    private static JSONObject putNetProps(JSONObject obj, NetworkCapabilities caps, LinkProperties lp) throws Exception {
        obj.put("validated", caps != null && caps.hasCapability(NetworkCapabilities.NET_CAPABILITY_VALIDATED))
           .put("captive_portal", caps != null && caps.hasCapability(NetworkCapabilities.NET_CAPABILITY_CAPTIVE_PORTAL))
           .put("has_http_proxy", hasHttpProxy(lp))
           .put("dns_servers", dnsServersJson(lp))
           .put("transports", transportsJson(caps));
        String portalUrl = captivePortalUrl(lp);
        if (portalUrl != null) obj.put("portal_url", portalUrl);
        return obj;
    }

    private static String captivePortalUrl(LinkProperties lp) {
        if (lp == null) return null;
        try {
            Object data = LinkProperties.class.getMethod("getCaptivePortalData").invoke(lp);
            if (data == null) return null;
            Object uri = data.getClass().getMethod("getUserPortalUrl").invoke(data);
            if (uri == null) return null;
            String s = uri.toString().trim();
            return s.isEmpty() ? null : s;
        } catch (Throwable ignored) {
            return null;
        }
    }

    private static boolean isTrackedWanIface(String iface) {
        return iface != null && (iface.equals("wlan0") || iface.equals("eth0") || iface.startsWith("ccmni"));
    }

    private static boolean hasHttpProxy(LinkProperties lp) {
        if (lp == null) return false;
        ProxyInfo proxy = lp.getHttpProxy();
        if (proxy == null) return false;
        String host = proxy.getHost();
        Uri pac = proxy.getPacFileUrl();
        return (host != null && !host.isEmpty()) || (pac != null && !Uri.EMPTY.equals(pac));
    }

    private static JSONArray dnsServersJson(LinkProperties lp) {
        JSONArray arr = new JSONArray();
        if (lp == null) return arr;
        for (InetAddress addr : lp.getDnsServers()) {
            if (addr != null) {
                String host = addr.getHostAddress();
                if (host != null && !host.isEmpty()) arr.put(host);
            }
        }
        return arr;
    }

    private static JSONArray transportsJson(NetworkCapabilities caps) {
        JSONArray arr = new JSONArray();
        if (caps == null) return arr;
        for (int i = 0; i < TRANSPORT_TYPES.length; i++) {
            if (caps.hasTransport(TRANSPORT_TYPES[i])) arr.put(TRANSPORT_NAMES[i]);
        }
        return arr;
    }
}
